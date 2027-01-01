//! Path A DX12 composition swapchain uploader reusing `wgpu`'s `ID3D12Device` / `ID3D12CommandQueue`.
//! - Explicit COM `AddRef` when bridging `wgpu-hal` (`windows-core 0.58`) to `windows 0.62`.
//! - Independent `CommandAllocator`, `CommandList`, `Fence`, and reusable Win32 `Event` handle.
//! - Strict `1000 ms` fence wait timeout (never `INFINITE`) and `DeviceLost` classification.
//! - Transient `256 B`-aligned upload buffer freed immediately after upload.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::time::Instant;

use windows::core::{IUnknown, Interface};
use windows::UI::Composition::{Compositor, ICompositionSurface};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::{
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource, D3D12_COMMAND_LIST_TYPE_DIRECT,
    D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_UPLOAD,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0,
    D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_BARRIER_FLAG_NONE,
    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_TRANSITION_BARRIER,
    D3D12_SUBRESOURCE_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIFactory2, IDXGISwapChain1, IDXGISwapChain3,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::WinRT::Composition::ICompositorInterop;

const FENCE_WAIT_TIMEOUT_MS: u32 = 1000;

#[derive(Debug)]
pub(crate) enum Dx12Error {
    DeviceLost(String),
    Other(String),
}

impl std::fmt::Display for Dx12Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DeviceLost(s) | Self::Other(s) => f.write_str(s),
        }
    }
}

fn is_device_lost_hr(hr: windows::core::HRESULT) -> bool {
    hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET || hr == DXGI_ERROR_DEVICE_HUNG
}

/// Safely extracts `ID3D12Device` and `ID3D12CommandQueue` from `wgpu` DX12 backend with explicit
/// COM `AddRef` across the `windows-core 0.58 -> 0.62` boundary. Returns `None` on non-DX12 backends.
pub(crate) fn extract_wgpu_dx12(device: &wgpu::Device) -> Option<(ID3D12Device, ID3D12CommandQueue)> {
    unsafe {
        let hal = device.as_hal::<wgpu::hal::api::Dx12>()?;
        let dev_ref = hal.raw_device();
        let q_ref = hal.raw_queue();
        if std::mem::size_of_val(dev_ref) != std::mem::size_of::<*mut c_void>()
            || std::mem::size_of_val(q_ref) != std::mem::size_of::<*mut c_void>()
        {
            return None;
        }
        let dev_ptr: *mut c_void = std::mem::transmute_copy(dev_ref);
        let q_ptr: *mut c_void = std::mem::transmute_copy(q_ref);
        // `from_raw_borrowed` does NOT take ownership; `.clone()` triggers explicit `AddRef`.
        let d12 = ID3D12Device::from_raw_borrowed(&dev_ptr)?.clone();
        let q12 = ID3D12CommandQueue::from_raw_borrowed(&q_ptr)?.clone();
        Some((d12, q12))
    }
}

pub(crate) struct Dx12SwapPair {
    pub sc_sh: IDXGISwapChain3,
    pub sc_fg: IDXGISwapChain3,
    pub surf_sh: ICompositionSurface,
    pub surf_fg: ICompositionSurface,
    pub w: u32,
    pub h: u32,
}

pub(crate) struct Dx12HudUploader {
    dev: ID3D12Device,
    queue: ID3D12CommandQueue,
    alloc: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    fence_val: u64,
    event: HANDLE,
    pair: Option<Dx12SwapPair>,
    last_upload_ms: f64,
}

impl Dx12HudUploader {
    pub(crate) fn new(dev: ID3D12Device, queue: ID3D12CommandQueue) -> Result<Self, String> {
        unsafe {
            let alloc: ID3D12CommandAllocator = dev
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .map_err(|e| format!("CreateCommandAllocator: {e}"))?;
            let list: ID3D12GraphicsCommandList = dev
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .map_err(|e| format!("CreateCommandList: {e}"))?;
            list.Close().map_err(|e| format!("Close initial list: {e}"))?;
            let fence: ID3D12Fence = dev
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .map_err(|e| format!("CreateFence: {e}"))?;
            let event = CreateEventW(None, false, false, None)
                .map_err(|e| format!("CreateEventW: {e}"))?;
            Ok(Self {
                dev,
                queue,
                alloc,
                list,
                fence,
                fence_val: 0,
                event,
                pair: None,
                last_upload_ms: 0.0,
            })
        }
    }

    pub(crate) fn check_device_ok(&self) -> bool {
        unsafe { self.dev.GetDeviceRemovedReason().is_ok() }
    }

    pub(crate) fn last_upload_ms(&self) -> f64 {
        self.last_upload_ms
    }

    pub(crate) fn wait_fence(&self) -> Result<(), Dx12Error> {
        unsafe {
            if self.fence.GetCompletedValue() < self.fence_val {
                self.fence
                    .SetEventOnCompletion(self.fence_val, self.event)
                    .map_err(|e| Dx12Error::DeviceLost(format!("SetEventOnCompletion: {e}")))?;
                let rc = WaitForSingleObject(self.event, FENCE_WAIT_TIMEOUT_MS);
                if rc != WAIT_OBJECT_0 {
                    return Err(Dx12Error::DeviceLost(format!(
                        "fence wait timeout/error rc={} ({FENCE_WAIT_TIMEOUT_MS}ms)",
                        rc.0
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn ensure_swap_pair(
        &mut self,
        comp: &Compositor,
        w: u32,
        h: u32,
    ) -> Result<(&ICompositionSurface, &ICompositionSurface, bool), Dx12Error> {
        let needs_new = !matches!(self.pair, Some(ref p) if p.w == w && p.h == h);
        if needs_new {
            let _ = self.wait_fence();
            self.pair = None;
            unsafe {
                let fac: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))
                    .map_err(|e| Dx12Error::Other(format!("CreateDXGIFactory2: {e}")))?;
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: w.max(1),
                    Height: h.max(1),
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    Stereo: false.into(),
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    Flags: 0,
                };
                let q_unk: IUnknown = self
                    .queue
                    .cast()
                    .map_err(|e| Dx12Error::Other(format!("queue cast IUnknown: {e}")))?;
                let sc1_sh: IDXGISwapChain1 = fac
                    .CreateSwapChainForComposition(&q_unk, &desc, None)
                    .map_err(|e| Dx12Error::Other(format!("CreateSwapChain shadow: {e}")))?;
                let sc1_fg: IDXGISwapChain1 = fac
                    .CreateSwapChainForComposition(&q_unk, &desc, None)
                    .map_err(|e| Dx12Error::Other(format!("CreateSwapChain fg: {e}")))?;
                let ci: ICompositorInterop = comp
                    .cast()
                    .map_err(|e| Dx12Error::Other(format!("cast ICompositorInterop: {e}")))?;
                let surf_sh = ci
                    .CreateCompositionSurfaceForSwapChain(&sc1_sh)
                    .map_err(|e| Dx12Error::Other(format!("CreateSurface shadow: {e}")))?;
                let surf_fg = ci
                    .CreateCompositionSurfaceForSwapChain(&sc1_fg)
                    .map_err(|e| Dx12Error::Other(format!("CreateSurface fg: {e}")))?;
                let sc_sh: IDXGISwapChain3 = sc1_sh
                    .cast()
                    .map_err(|e| Dx12Error::Other(format!("cast SwapChain3 shadow: {e}")))?;
                let sc_fg: IDXGISwapChain3 = sc1_fg
                    .cast()
                    .map_err(|e| Dx12Error::Other(format!("cast SwapChain3 fg: {e}")))?;
                self.pair = Some(Dx12SwapPair { sc_sh, sc_fg, surf_sh, surf_fg, w, h });
            }
        }
        let p = self.pair.as_ref().unwrap();
        Ok((&p.surf_sh, &p.surf_fg, needs_new))
    }

    /// Waits for GPU idle and drops both swapchains (caller MUST unbind DWM brushes/surfaces first).
    pub(crate) fn release_swap_pair(&mut self) {
        let _ = self.wait_fence();
        self.pair = None;
    }

    pub(crate) fn upload_pbgra(
        &mut self,
        is_fg: bool,
        w: u32,
        h: u32,
        pbgra: &[u8],
    ) -> Result<f64, Dx12Error> {
        let t0 = Instant::now();
        let sc = {
            let p = self
                .pair
                .as_ref()
                .ok_or_else(|| Dx12Error::Other("swapchain pair missing".to_string()))?;
            if is_fg { p.sc_fg.clone() } else { p.sc_sh.clone() }
        };
        let row_pitch = ((w * 4) + 255) & !255; // D3D12_TEXTURE_DATA_PITCH_ALIGNMENT = 256
        let buf_bytes = (row_pitch as u64) * (h as u64);

        unsafe {
            let hp = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
            let rd = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: buf_bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut upload_buf_opt: Option<ID3D12Resource> = None;
            self.dev
                .CreateCommittedResource(
                    &hp,
                    D3D12_HEAP_FLAG_NONE,
                    &rd,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    None,
                    &mut upload_buf_opt,
                )
                .map_err(|e| {
                    if is_device_lost_hr(e.code()) {
                        Dx12Error::DeviceLost(format!("upload CreateCommittedResource: {e}"))
                    } else {
                        Dx12Error::Other(format!("upload CreateCommittedResource: {e}"))
                    }
                })?;
            let upload_buf = upload_buf_opt
                .ok_or_else(|| Dx12Error::Other("upload_buf returned null".to_string()))?;

            let mut mapped: *mut c_void = std::ptr::null_mut();
            upload_buf
                .Map(0, None, Some(&mut mapped))
                .map_err(|e| Dx12Error::Other(format!("upload Map: {e}")))?;
            let dst = mapped as *mut u8;
            let src_stride = (w * 4) as usize;
            let dst_stride = row_pitch as usize;
            for y in 0..(h as usize) {
                std::ptr::copy_nonoverlapping(
                    pbgra.as_ptr().add(y * src_stride),
                    dst.add(y * dst_stride),
                    src_stride,
                );
            }
            upload_buf.Unmap(0, None);

            let idx = sc.GetCurrentBackBufferIndex();
            let bb: ID3D12Resource = sc.GetBuffer(idx).map_err(|e| {
                if is_device_lost_hr(e.code()) {
                    Dx12Error::DeviceLost(format!("GetBuffer: {e}"))
                } else {
                    Dx12Error::Other(format!("GetBuffer: {e}"))
                }
            })?;

            self.alloc
                .Reset()
                .map_err(|e| Dx12Error::Other(format!("alloc Reset: {e}")))?;
            self.list
                .Reset(&self.alloc, None)
                .map_err(|e| Dx12Error::Other(format!("list Reset: {e}")))?;

            let make_barrier = |before, after| D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                        pResource: std::mem::transmute_copy(&bb),
                        Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                        StateBefore: before,
                        StateAfter: after,
                    }),
                },
            };
            self.list.ResourceBarrier(&[make_barrier(
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&bb),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let src_loc = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&upload_buf),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            Width: w,
                            Height: h,
                            Depth: 1,
                            RowPitch: row_pitch,
                        },
                    },
                },
            };
            self.list.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
            self.list.ResourceBarrier(&[make_barrier(
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
            self.list
                .Close()
                .map_err(|e| Dx12Error::Other(format!("list Close: {e}")))?;

            let cl: ID3D12CommandList = self
                .list
                .cast()
                .map_err(|e| Dx12Error::Other(format!("cast ID3D12CommandList: {e}")))?;
            self.queue.ExecuteCommandLists(&[Some(cl)]);
            self.fence_val += 1;
            self.queue
                .Signal(&self.fence, self.fence_val)
                .map_err(|e| Dx12Error::DeviceLost(format!("queue Signal: {e}")))?;
            self.wait_fence()?;

            // Drop backbuffer & transient upload buffer before Present so VRAM stays tight.
            drop(bb);
            drop(upload_buf);

            let hr = sc.Present(0, DXGI_PRESENT(0));
            if hr.is_err() {
                return Err(if is_device_lost_hr(hr) {
                    Dx12Error::DeviceLost(format!("Present: 0x{:X}", hr.0 as u32))
                } else {
                    Dx12Error::Other(format!("Present: 0x{:X}", hr.0 as u32))
                });
            }
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.last_upload_ms = ms;
        Ok(ms)
    }
}

impl Drop for Dx12HudUploader {
    fn drop(&mut self) {
        let _ = self.wait_fence();
        self.pair = None;
        unsafe {
            if !self.event.is_invalid() {
                let _ = CloseHandle(self.event);
                self.event = HANDLE::default();
            }
        }
    }
}
