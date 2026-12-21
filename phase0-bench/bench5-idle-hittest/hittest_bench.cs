using System;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;

// Strictly C# 5 compatible (compiled via .NET Framework csc.exe v4.0.30319)
class HitTestBenchForm : Form
{
    private const int WM_NCHITTEST = 0x0084;
    private const int HTCLIENT = 1;
    private const int HTTRANSPARENT = -1;
    private const int GWL_EXSTYLE = -20;
    private const int WS_EX_TRANSPARENT = 0x00000020;
    private const int WS_EX_TOOLWINDOW = 0x00000080;
    private const int WS_EX_NOACTIVATE = 0x08000000;

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X; public int Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct FILETIME
    {
        public uint dwLowDateTime;
        public uint dwHighDateTime;
    }

    [DllImport("user32.dll")]
    private static extern bool GetCursorPos(out POINT lpPoint);

    [DllImport("user32.dll")]
    private static extern int GetWindowLong(IntPtr hWnd, int nIndex);

    [DllImport("user32.dll")]
    private static extern int SetWindowLong(IntPtr hWnd, int nIndex, int dwNewLong);

    [DllImport("user32.dll")]
    private static extern IntPtr SendMessage(IntPtr hWnd, int Msg, IntPtr wParam, IntPtr lParam);

    [DllImport("kernel32.dll")]
    private static extern bool GetProcessTimes(
        IntPtr hProcess, out FILETIME lpCreationTime, out FILETIME lpExitTime,
        out FILETIME lpKernelTime, out FILETIME lpUserTime);

    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    private readonly string mode;
    private readonly int runSeconds;
    private readonly string outPath;
    private readonly Timer pollTimer;
    private readonly Timer stopTimer;
    private readonly Stopwatch sw = new Stopwatch();
    private long pollWakeups = 0;
    private long nchittestCalls = 0;
    private double startCpuMs = 0;

    private static double FileTimeToMs(FILETIME ft)
    {
        ulong ticks = (((ulong)ft.dwHighDateTime) << 32) | ft.dwLowDateTime;
        return ticks / 10000.0;
    }

    private static double GetTotalCpuMs()
    {
        FILETIME ct, et, kt, ut;
        GetProcessTimes(GetCurrentProcess(), out ct, out et, out kt, out ut);
        return FileTimeToMs(kt) + FileTimeToMs(ut);
    }

    public HitTestBenchForm(string mode, int seconds, string outFile)
    {
        this.mode = mode;
        this.runSeconds = seconds;
        this.outPath = outFile;
        this.FormBorderStyle = FormBorderStyle.None;
        this.ShowInTaskbar = false;
        this.StartPosition = FormStartPosition.Manual;
        this.Location = new Point(100, 100);
        this.Size = new Size(280, 280);
        this.BackColor = Color.Magenta;
        this.TransparencyKey = Color.Magenta;
        this.TopMost = true;

        if (mode == "poll30hz")
        {
            this.pollTimer = new Timer();
            this.pollTimer.Interval = 33; // ~30Hz polling
            this.pollTimer.Tick += new EventHandler(OnPollTick);
        }

        if (mode != "selftest")
        {
            this.stopTimer = new Timer();
            this.stopTimer.Interval = Math.Max(1000, seconds * 1000);
            this.stopTimer.Tick += new EventHandler(OnStopTick);
        }
    }

    protected override CreateParams CreateParams
    {
        get
        {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            return cp;
        }
    }

    private int EvalCircleHitTest(int screenX, int screenY)
    {
        int lx = screenX - this.Left;
        int ly = screenY - this.Top;
        int dx = lx - 140;
        int dy = ly - 140;
        return (dx * dx + dy * dy <= 125 * 125) ? HTCLIENT : HTTRANSPARENT;
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == WM_NCHITTEST && (mode == "nchittest" || mode == "selftest"))
        {
            nchittestCalls++;
            int lp = m.LParam.ToInt32();
            int sx = (short)(lp & 0xFFFF);
            int sy = (short)((lp >> 16) & 0xFFFF);
            m.Result = new IntPtr(EvalCircleHitTest(sx, sy));
            return;
        }
        base.WndProc(ref m);
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        if (mode == "selftest") return;
        startCpuMs = GetTotalCpuMs();
        sw.Start();
        if (pollTimer != null) pollTimer.Start();
        if (stopTimer != null) stopTimer.Start();
    }

    private void OnPollTick(object sender, EventArgs e)
    {
        pollWakeups++;
        POINT pt;
        GetCursorPos(out pt);
        int hit = EvalCircleHitTest(pt.X, pt.Y);
        int ex = GetWindowLong(this.Handle, GWL_EXSTYLE);
        if (hit == HTTRANSPARENT && (ex & WS_EX_TRANSPARENT) == 0)
        {
            SetWindowLong(this.Handle, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT);
        }
        else if (hit == HTCLIENT && (ex & WS_EX_TRANSPARENT) != 0)
        {
            SetWindowLong(this.Handle, GWL_EXSTYLE, ex & ~WS_EX_TRANSPARENT);
        }
    }

    private void OnStopTick(object sender, EventArgs e)
    {
        if (pollTimer != null) pollTimer.Stop();
        if (stopTimer != null) stopTimer.Stop();
        double elapsedSec = sw.Elapsed.TotalSeconds;
        double cpuDeltaMs = GetTotalCpuMs() - startCpuMs;
        Process proc = Process.GetCurrentProcess();
        proc.Refresh();
        double wsMb = proc.WorkingSet64 / (1024.0 * 1024.0);
        double privMb = proc.PrivateMemorySize64 / (1024.0 * 1024.0);
        string json = string.Format(
            CultureInfo.InvariantCulture,
            "{{\"mode\":\"{0}\",\"elapsedSec\":{1:F3},\"pollWakeups\":{2},\"wakeupsPerSec\":{3:F2},\"nchittestCalls\":{4},\"cpuDeltaMs\":{5:F3},\"workingSetMb\":{6:F2},\"privateMb\":{7:F2} }}",
            mode, elapsedSec, pollWakeups, pollWakeups / Math.Max(0.001, elapsedSec), nchittestCalls, cpuDeltaMs, wsMb, privMb);
        if (!string.IsNullOrEmpty(outPath)) File.WriteAllText(outPath, json);
        this.Close();
    }

    private static IntPtr MakeLParam(int x, int y)
    {
        return new IntPtr((y << 16) | (x & 0xFFFF));
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            if (pollTimer != null) pollTimer.Dispose();
            if (stopTimer != null) stopTimer.Dispose();
        }
        base.Dispose(disposing);
    }

    [STAThread]
    static int Main(string[] args)
    {
        string mode = "nchittest";
        int seconds = 12;
        string outFile = "";
        for (int i = 0; i < args.Length; i++)
        {
            if (args[i] == "--selftest") mode = "selftest";
            else if (args[i].StartsWith("--mode=")) mode = args[i].Substring(7);
            else if (args[i].StartsWith("--seconds="))
            {
                int parsed;
                if (int.TryParse(args[i].Substring(10), out parsed)) seconds = parsed;
            }
            else if (args[i].StartsWith("--out=")) outFile = args[i].Substring(6);
        }

        if (mode == "selftest")
        {
            using (HitTestBenchForm form = new HitTestBenchForm("selftest", 1, ""))
            {
                IntPtr h = form.Handle; // force HWND creation
                // Location is (100,100), disc center is (240,240), corner is (105,105)
                int rCenter = SendMessage(h, WM_NCHITTEST, IntPtr.Zero, MakeLParam(240, 240)).ToInt32();
                int rEdgeIn = SendMessage(h, WM_NCHITTEST, IntPtr.Zero, MakeLParam(360, 240)).ToInt32();  // d=120 <= 125
                int rEdgeOut = SendMessage(h, WM_NCHITTEST, IntPtr.Zero, MakeLParam(370, 240)).ToInt32(); // d=130 > 125
                int rCorner = SendMessage(h, WM_NCHITTEST, IntPtr.Zero, MakeLParam(105, 105)).ToInt32();
                bool ok = (rCenter == HTCLIENT) && (rEdgeIn == HTCLIENT) && (rEdgeOut == HTTRANSPARENT) && (rCorner == HTTRANSPARENT);
                string res = string.Format(
                    "{{\"selftest_ok\":{0},\"center\":{1},\"edge_in\":{2},\"edge_out\":{3},\"corner\":{4}}}",
                    ok ? "true" : "false", rCenter, rEdgeIn, rEdgeOut, rCorner);
                if (!string.IsNullOrEmpty(outFile)) File.WriteAllText(outFile, res);
                return ok ? 0 : 2;
            }
        }

        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.Run(new HitTestBenchForm(mode, seconds, outFile));
        return 0;
    }
}
