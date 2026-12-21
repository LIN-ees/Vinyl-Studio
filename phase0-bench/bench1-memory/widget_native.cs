using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;

// Strictly C# 5 compatible (compiled via .NET Framework csc.exe v4.0.30319)
class VinylNativeWidget : Form
{
    private const int WS_EX_LAYERED = 0x80000;
    private const int WS_EX_TOOLWINDOW = 0x00000080;
    private const int WS_EX_NOACTIVATE = 0x08000000;
    private const int ULW_ALPHA = 0x00000002;
    private const byte AC_SRC_OVER = 0x00;
    private const byte AC_SRC_ALPHA = 0x01;

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X; public int Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct SIZE { public int Width; public int Height; }

    [StructLayout(LayoutKind.Sequential, Pack = 1)]
    private struct BLENDFUNCTION
    {
        public byte BlendOp;
        public byte BlendFlags;
        public byte SourceConstantAlpha;
        public byte AlphaFormat;
    }

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool UpdateLayeredWindow(
        IntPtr hwnd, IntPtr hdcDst, ref POINT pptDst, ref SIZE psize,
        IntPtr hdcSrc, ref POINT pptSrc, int crKey, ref BLENDFUNCTION pblend, int dwFlags);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern IntPtr GetDC(IntPtr hWnd);

    [DllImport("user32.dll")]
    private static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);

    [DllImport("gdi32.dll", SetLastError = true)]
    private static extern IntPtr CreateCompatibleDC(IntPtr hDC);

    [DllImport("gdi32.dll", SetLastError = true)]
    private static extern bool DeleteDC(IntPtr hdc);

    [DllImport("gdi32.dll")]
    private static extern IntPtr SelectObject(IntPtr hDC, IntPtr hObject);

    [DllImport("gdi32.dll")]
    private static extern bool DeleteObject(IntPtr hObject);

    private readonly Timer animTimer;
    private readonly Stopwatch sw = new Stopwatch();
    private readonly int runSeconds;
    private readonly string outPath;
    private readonly Bitmap frameBmp;
    private readonly int dim = 280;
    private float theta = 0f;
    private int frameCount = 0;

    public VinylNativeWidget(int seconds, string outFile)
    {
        this.runSeconds = seconds;
        this.outPath = outFile;
        this.FormBorderStyle = FormBorderStyle.None;
        this.ShowInTaskbar = false;
        this.StartPosition = FormStartPosition.Manual;
        this.Location = new Point(120, 120);
        this.Size = new Size(dim, dim);
        this.TopMost = true;
        this.frameBmp = new Bitmap(dim, dim, PixelFormat.Format32bppArgb);

        this.animTimer = new Timer();
        this.animTimer.Interval = 33; // ~30 fps
        this.animTimer.Tick += new EventHandler(OnTick);
    }

    protected override CreateParams CreateParams
    {
        get
        {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            return cp;
        }
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        sw.Start();
        RenderFrame();
        animTimer.Start();
    }

    private void OnTick(object sender, EventArgs e)
    {
        theta += 0.115f; // ~33.3 RPM at 30fps
        RenderFrame();
        frameCount++;
        if (sw.Elapsed.TotalSeconds >= runSeconds)
        {
            animTimer.Stop();
            WriteReport();
            this.Close();
        }
    }

    private void RenderFrame()
    {
        using (Graphics g = Graphics.FromImage(frameBmp))
        {
            g.Clear(Color.Transparent);
            g.SmoothingMode = SmoothingMode.AntiAlias;
            float cx = dim * 0.5f;
            float cy = dim * 0.5f;
            float rDisc = 112f;

            // Soft drop shadow
            using (SolidBrush sh = new SolidBrush(Color.FromArgb(95, 0, 0, 0)))
            {
                g.FillEllipse(sh, cx - rDisc - 3f, cy - rDisc + 5f, rDisc * 2f + 6f, rDisc * 2f + 6f);
            }

            // Outer translucent amber/slate vinyl disc
            using (LinearGradientBrush discBrush = new LinearGradientBrush(
                new RectangleF(cx - rDisc, cy - rDisc, rDisc * 2f, rDisc * 2f),
                Color.FromArgb(245, 32, 36, 54), Color.FromArgb(245, 118, 42, 62), 38f))
            {
                g.FillEllipse(discBrush, cx - rDisc, cy - rDisc, rDisc * 2f, rDisc * 2f);
            }

            // Concentric micro-grooves + track gaps
            for (float r = 42f; r < rDisc - 3f; r += 2.6f)
            {
                bool isGap = (Math.Abs(r - 60f) < 1.8f || Math.Abs(r - 82f) < 1.8f || Math.Abs(r - 98f) < 1.8f);
                int alpha = isGap ? 110 : 28;
                using (Pen p = new Pen(Color.FromArgb(alpha, isGap ? 8 : 225, isGap ? 8 : 230, isGap ? 12 : 245), isGap ? 1.5f : 0.7f))
                {
                    g.DrawEllipse(p, cx - r, cy - r, r * 2f, r * 2f);
                }
            }

            // Anisotropic bowtie sheen
            using (GraphicsPath wedge = new GraphicsPath())
            {
                wedge.AddPie(cx - rDisc, cy - rDisc, rDisc * 2f, rDisc * 2f, 22f, 32f);
                wedge.AddPie(cx - rDisc, cy - rDisc, rDisc * 2f, rDisc * 2f, 202f, 32f);
                using (SolidBrush sb = new SolidBrush(Color.FromArgb(46, 255, 248, 232)))
                {
                    g.FillPath(sb, wedge);
                }
            }

            // Rotating center label
            GraphicsState st = g.Save();
            g.TranslateTransform(cx, cy);
            g.RotateTransform(theta * 57.29578f);
            using (SolidBrush lbl = new SolidBrush(Color.FromArgb(255, 237, 174, 73)))
            {
                g.FillEllipse(lbl, -38f, -38f, 76f, 76f);
            }
            using (SolidBrush arc = new SolidBrush(Color.FromArgb(255, 30, 39, 73)))
            {
                g.FillPie(arc, -38f, -38f, 76f, 76f, 0f, 180f);
            }
            using (Pen ring = new Pen(Color.FromArgb(140, 255, 255, 255), 1.4f))
            {
                g.DrawEllipse(ring, -28f, -28f, 56f, 56f);
            }
            g.Restore(st);

            // Spindle hole
            using (SolidBrush sp = new SolidBrush(Color.FromArgb(255, 215, 220, 230)))
            {
                g.FillEllipse(sp, cx - 3.5f, cy - 3.5f, 7f, 7f);
            }

            // Tonearm
            using (Pen arm = new Pen(Color.FromArgb(245, 210, 214, 222), 4.2f))
            {
                arm.StartCap = LineCap.Round;
                arm.EndCap = LineCap.Round;
                g.DrawLine(arm, 236f, 44f, 198f, 176f);
            }
            using (SolidBrush pivot = new SolidBrush(Color.FromArgb(255, 80, 84, 94)))
            {
                g.FillEllipse(pivot, 222f, 30f, 28f, 28f);
            }
        }
        PushLayeredBitmap(frameBmp);
    }

    private void PushLayeredBitmap(Bitmap bitmap)
    {
        IntPtr screenDc = GetDC(IntPtr.Zero);
        IntPtr memDc = CreateCompatibleDC(screenDc);
        IntPtr hBitmap = IntPtr.Zero;
        IntPtr oldBitmap = IntPtr.Zero;
        try
        {
            hBitmap = bitmap.GetHbitmap(Color.FromArgb(0));
            oldBitmap = SelectObject(memDc, hBitmap);
            SIZE size = new SIZE();
            size.Width = bitmap.Width;
            size.Height = bitmap.Height;
            POINT src = new POINT();
            src.X = 0; src.Y = 0;
            POINT dst = new POINT();
            dst.X = this.Left; dst.Y = this.Top;
            BLENDFUNCTION blend = new BLENDFUNCTION();
            blend.BlendOp = AC_SRC_OVER;
            blend.BlendFlags = 0;
            blend.SourceConstantAlpha = 255;
            blend.AlphaFormat = AC_SRC_ALPHA;
            UpdateLayeredWindow(this.Handle, screenDc, ref dst, ref size, memDc, ref src, 0, ref blend, ULW_ALPHA);
        }
        finally
        {
            ReleaseDC(IntPtr.Zero, screenDc);
            if (hBitmap != IntPtr.Zero)
            {
                SelectObject(memDc, oldBitmap);
                DeleteObject(hBitmap);
            }
            DeleteDC(memDc);
        }
    }

    private void WriteReport()
    {
        if (string.IsNullOrEmpty(outPath)) return;
        Process proc = Process.GetCurrentProcess();
        proc.Refresh();
        double wsMb = proc.WorkingSet64 / (1024.0 * 1024.0);
        double privMb = proc.PrivateMemorySize64 / (1024.0 * 1024.0);
        string json = string.Format(
            CultureInfo.InvariantCulture,
            "{{\"frames\":{0},\"elapsedSec\":{1:F2},\"workingSetMb\":{2:F2},\"privateMb\":{3:F2},\"pid\":{4} }}",
            frameCount, sw.Elapsed.TotalSeconds, wsMb, privMb, proc.Id);
        File.WriteAllText(outPath, json);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            if (animTimer != null) animTimer.Dispose();
            if (frameBmp != null) frameBmp.Dispose();
        }
        base.Dispose(disposing);
    }

    [STAThread]
    static void Main(string[] args)
    {
        int seconds = 10;
        string outFile = "";
        for (int i = 0; i < args.Length; i++)
        {
            if (args[i].StartsWith("--seconds="))
            {
                int parsed;
                if (int.TryParse(args[i].Substring(10), out parsed)) seconds = parsed;
            }
            else if (args[i].StartsWith("--out="))
            {
                outFile = args[i].Substring(6);
            }
        }
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.Run(new VinylNativeWidget(seconds, outFile));
    }
}
