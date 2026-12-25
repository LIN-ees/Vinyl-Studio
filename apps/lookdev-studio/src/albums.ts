/**
 * Curated high-resolution procedural album covers (512x512 offscreen canvas).
 * Gives instant studio-grade center labels and rich distinct OKLab palettes with zero external assets.
 */

export interface DemoAlbum {
  id: string;
  title: string;
  artist: string;
  catalog: string;
  bands: [number, number, number, number];
  defaultFinish: 'classic' | 'liquid' | 'holo_glitter' | 'pearl';
  draw: (ctx: CanvasRenderingContext2D, size: number) => void;
}

function drawLabelTypography(
  ctx: CanvasRenderingContext2D,
  s: number,
  title: string,
  artist: string,
  catalog: string,
  fg: string,
  accent: string,
  opts?: { subWeight?: number; artistFg?: string; artistAlpha?: number },
): void {
  ctx.save();
  ctx.textAlign = 'center';
  ctx.fillStyle = fg;
  ctx.font = `700 ${Math.round(s * 0.106)}px "Georgia", serif`;
  ctx.fillText(title, s / 2, s * 0.34);

  ctx.fillStyle = accent;
  ctx.font = `${opts?.subWeight ?? 600} ${Math.round(s * 0.044)}px ui-sans-serif, system-ui, sans-serif`;
  ctx.fillText(`SIDE A  ·  ${catalog}`, s / 2, s * 0.66);

  ctx.fillStyle = opts?.artistFg ?? fg;
  ctx.globalAlpha = opts?.artistAlpha ?? 0.86;
  ctx.font = `600 ${Math.round(s * 0.052)}px ui-sans-serif, system-ui, sans-serif`;
  ctx.fillText(artist.toUpperCase(), s / 2, s * 0.745);
  ctx.restore();
}

export const DEMO_ALBUMS: DemoAlbum[] = [
  {
    id: 'midnight_velvet',
    title: 'VELVET',
    artist: 'Midnight Press',
    catalog: 'VS-001',
    bands: [0.19, 0.39, 0.60, 0.80],
    defaultFinish: 'liquid',
    draw(ctx, s) {
      const g = ctx.createLinearGradient(0, 0, s, s);
      g.addColorStop(0, '#2a182e');
      g.addColorStop(0.52, '#7d2f46');
      g.addColorStop(1, '#d9783e');
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, s, s);

      // Tasteful half-arc studio graphic
      ctx.fillStyle = 'rgba(20, 14, 28, 0.62)';
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.56, s * 0.34, Math.PI, 0, false);
      ctx.lineTo(s * 0.84, s);
      ctx.lineTo(s * 0.16, s);
      ctx.closePath();
      ctx.fill();

      ctx.strokeStyle = 'rgba(248, 212, 162, 0.42)';
      ctx.lineWidth = s * 0.008;
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.5, s * 0.41, 0, Math.PI * 2);
      ctx.stroke();

      drawLabelTypography(ctx, s, 'VELVET', 'Midnight Press', 'VS-001', '#f9efe3', '#f0b66d');
    },
  },
  {
    id: 'kyoto_rain',
    title: 'KYOTO',
    artist: 'Kamo Trio',
    catalog: 'VS-002',
    bands: [0.22, 0.45, 0.67, 0.84],
    defaultFinish: 'classic',
    draw(ctx, s) {
      const g = ctx.createLinearGradient(0, s, s, 0);
      g.addColorStop(0, '#0f2428');
      g.addColorStop(0.58, '#1e5252');
      g.addColorStop(1, '#689d8b');
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, s, s);

      // Subtle rising sun crimson disc
      ctx.fillStyle = '#c8503c';
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.5, s * 0.18, 0, Math.PI * 2);
      ctx.fill();

      ctx.strokeStyle = 'rgba(235, 232, 220, 0.25)';
      ctx.lineWidth = s * 0.006;
      for (let i = 0; i < 4; i++) {
        ctx.beginPath();
        ctx.moveTo(s * 0.14, s * (0.58 + i * 0.06));
        ctx.lineTo(s * 0.86, s * (0.58 + i * 0.06));
        ctx.stroke();
      }
      drawLabelTypography(ctx, s, 'KYOTO', 'Kamo Trio', 'VS-002', '#f0ece1', '#eab195');
    },
  },
  {
    id: 'solaris_gold',
    title: 'SOLARIS',
    artist: 'Atelier Nord',
    catalog: 'VS-003',
    bands: [0.16, 0.35, 0.56, 0.77],
    defaultFinish: 'pearl',
    draw(ctx, s) {
      const g = ctx.createRadialGradient(s * 0.50, s * 0.56, s * 0.04, s * 0.5, s * 0.5, s * 0.65);
      g.addColorStop(0, '#dea458');
      g.addColorStop(0.5, '#a85c2e');
      g.addColorStop(1, '#3f1d16');
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, s, s);

      ctx.strokeStyle = 'rgba(255, 244, 214, 0.52)';
      ctx.lineWidth = s * 0.01;
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.5, s * 0.38, 0, Math.PI * 2);
      ctx.stroke();
      ctx.lineWidth = s * 0.004;
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.5, s * 0.29, 0, Math.PI * 2);
      ctx.stroke();

      drawLabelTypography(ctx, s, 'SOLARIS', 'Atelier Nord', 'VS-003', '#fff7e8', '#f6dda0');
    },
  },
  {
    id: 'arctic_glass',
    title: 'PRISM',
    artist: 'Glassworks',
    catalog: 'VS-004',
    bands: [0.24, 0.44, 0.63, 0.81],
    defaultFinish: 'holo_glitter',
    draw(ctx, s) {
      // Rotation-invariant, center-symmetric deep indigo radial base (no baked directional lighting)
      const g = ctx.createRadialGradient(s * 0.5, s * 0.5, s * 0.05, s * 0.5, s * 0.5, s * 0.54);
      g.addColorStop(0, '#234682');
      g.addColorStop(0.55, '#183262');
      g.addColorStop(1, '#102042');
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, s, s);

      // Subtle concentric hairline rings
      ctx.strokeStyle = 'rgba(214, 235, 255, 0.30)';
      ctx.lineWidth = s * 0.007;
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.5, s * 0.39, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = 'rgba(214, 235, 255, 0.14)';
      ctx.lineWidth = s * 0.0035;
      ctx.beginPath();
      ctx.arc(s * 0.5, s * 0.5, s * 0.305, 0, Math.PI * 2);
      ctx.stroke();

      drawLabelTypography(ctx, s, 'PRISM', 'Glassworks', 'VS-004', '#f2f7ff', '#d6ebff', {
        subWeight: 700,
        artistFg: '#ffffff',
        artistAlpha: 0.95,
      });
    },
  },
];

export function renderAlbumCover(album: DemoAlbum, size = 512): HTMLCanvasElement {
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d')!;
  album.draw(ctx, size);
  return c;
}
