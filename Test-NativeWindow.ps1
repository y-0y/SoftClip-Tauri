# Windows desktop smoke test. Only the new synthetic --preview child is controlled.
# From the portable folder: .\Test-NativeWindow.ps1
# From the source tree:    .\scripts\Test-NativeWindow.ps1 -Exe .\target\release\softclip-rust.exe
param([string]$Exe = (Join-Path $PSScriptRoot 'softclip-rust.exe'))
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'A Windows desktop is required.' }
$app = Get-Item -LiteralPath $Exe
if ($app.PSIsContainer -or $app.Name -ne 'softclip-rust.exe') { throw 'Expected softclip-rust.exe.' }
if (-not ('SoftClipPreviewSmoke' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public static class SoftClipPreviewSmoke {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential)] struct Point { public int x, y; }
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32")] static extern bool IsZoomed(IntPtr h);
    [DllImport("user32")] static extern int GetWindowLongW(IntPtr h, int index);
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32")] static extern bool ClientToScreen(IntPtr h, ref Point p);
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] static extern bool SetWindowPos(IntPtr h, IntPtr z, int x, int y, int w, int height, uint flags);
    [DllImport("user32")] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint msg, IntPtr wp,
        IntPtr lp, uint flags, uint timeout, out IntPtr result);

    static bool Owned(Process p, IntPtr h) {
        uint owner;
        return h != IntPtr.Zero && !p.HasExited && GetWindowThreadProcessId(h, out owner) != 0 && owner == p.Id;
    }

    static IntPtr Send(Process p, IntPtr h, uint msg, int wp, int lp) {
        IntPtr result;
        if (!Owned(p, h) || SendMessageTimeoutW(h, msg, new IntPtr(wp), new IntPtr(lp),
                2, 2000, out result) == IntPtr.Zero)
            throw new InvalidOperationException("Preview window changed or failed to respond.");
        return result;
    }

    static void WaitFor(Func<bool> match, string step) {
        var timer = Stopwatch.StartNew();
        while (!match()) {
            if (timer.ElapsedMilliseconds > 6000) throw new TimeoutException(step);
            Thread.Sleep(50);
        }
    }

    public static void Run(string exe) {
        // Send WM_NCHITTEST in physical coordinates, even under an older PowerShell host.
        var previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        if (previous == IntPtr.Zero) throw new InvalidOperationException("Per-monitor DPI context unavailable.");
        try { RunPreview(exe); } finally { SetThreadDpiAwarenessContext(previous); }
    }

    static void RunPreview(string exe) {
        using (var p = Process.Start(new ProcessStartInfo(exe, "--preview --size 660x500") { UseShellExecute = false })) {
            var h = IntPtr.Zero;
            try {
                WaitFor(() => {
                    if (p.HasExited) throw new InvalidOperationException("Preview exited during startup.");
                    p.Refresh();
                    h = p.MainWindowHandle;
                    return Owned(p, h) && IsWindowVisible(h) && p.MainWindowTitle.EndsWith("SoftClip");
                }, "Preview did not open.");
                const int overlapped = 0x00CF0000; // caption, system menu, sizing frame, minimize + maximize
                if ((GetWindowLongW(h, -16) & overlapped) != overlapped)
                    throw new InvalidOperationException("Missing native window styles.");
                Rect r;
                var client = new Point();
                if (!GetWindowRect(h, out r) || !ClientToScreen(h, ref client))
                    throw new InvalidOperationException("Could not measure frame.");
                int midX = (r.left + r.right) / 2, midY = (r.top + client.y) / 2;
                if (Send(p, h, 0x84, 0, (midX & 65535) | (midY << 16)).ToInt32() != 2)
                    throw new InvalidOperationException("No draggable caption at the title bar midpoint.");
                var x = r.left + 8; var y = r.top + 6;
                var w = r.right - r.left - 42; var height = r.bottom - r.top - 26;
                if (!Owned(p, h) || !SetWindowPos(h, IntPtr.Zero, x, y, w, height, 0x4014))
                    throw new InvalidOperationException("Move/resize request failed.");
                WaitFor(() => {
                    Rect now;
                    return Owned(p, h) && GetWindowRect(h, out now) &&
                        Math.Abs(now.left - x) <= 2 && Math.Abs(now.top - y) <= 2 &&
                        Math.Abs(now.right - now.left - w) <= 2 && Math.Abs(now.bottom - now.top - height) <= 2;
                }, "Move/resize");
                foreach (int command in new[] { 0xF030, 0xF120, 0xF020, 0xF120 }) {
                    Send(p, h, 0x0112, command, 0); // WM_SYSCOMMAND: maximize, restore, minimize, restore
                    WaitFor(() => Owned(p, h) && IsWindowVisible(h) && IsIconic(h) == (command == 0xF020)
                        && IsZoomed(h) == (command == 0xF030), "Window command " + command.ToString("X"));
                }
                if (!Owned(p, h) || !p.CloseMainWindow() || !p.WaitForExit(5000) || p.ExitCode != 0)
                    throw new InvalidOperationException("Preview did not exit cleanly on Close.");
            } finally {
                if (Owned(p, h)) p.CloseMainWindow(); // Never terminate or address an existing SoftClip session.
            }
        }
    }
}
'@
}
[SoftClipPreviewSmoke]::Run($app.FullName)
'PASS: preview frame, draggable title, move, resize, maximize, restore, minimize and close.'

