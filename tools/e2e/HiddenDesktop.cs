// Starts a command on a new desktop of its own and waits for it (tools/e2e/hidden.ps1, PR 16). A window on that
// desktop can be activated and take the keys without ever reaching the person's screen: the desktop is never
// switched to. Every process the command starts inherits the desktop. The pattern of Prism's tools/e2e.
// The command runs in a job object of its own: past the time limit the whole tree under it ends with that job
// (build rule 4: by job, never by name).
using System;
using System.Runtime.InteropServices;

public static class FbHiddenDesktop {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct STARTUPINFO {
    public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
    public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
    public short wShowWindow, cbReserved2;
    public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
  }
  [StructLayout(LayoutKind.Sequential)]
  struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

  [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr sa);
  [DllImport("user32.dll", SetLastError = true)]
  static extern bool CloseDesktop(IntPtr desktop);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  static extern bool CreateProcess(string app, string cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags,
    IntPtr env, string cwd, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  static extern IntPtr CreateJobObject(IntPtr sa, string name);
  [DllImport("kernel32.dll", SetLastError = true)]
  static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
  [DllImport("kernel32.dll", SetLastError = true)]
  static extern bool TerminateJobObject(IntPtr job, uint code);
  [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr process, uint code);
  [DllImport("kernel32.dll")] static extern uint ResumeThread(IntPtr thread);
  [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint ms);
  [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr process, out uint code);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);

  // GENERIC_ALL on the new desktop; CREATE_NO_WINDOW for the command (its output goes to a file), CREATE_SUSPENDED
  // so it is in the job before it starts anything.
  const uint GENERIC_ALL = 0x10000000u;
  const uint CREATE_NO_WINDOW = 0x08000000u;
  const uint CREATE_SUSPENDED = 0x00000004u;
  const uint WAIT_TIMEOUT = 0x00000102u;
  // The exit code of a run that passed its time limit (as `timeout` on other systems).
  public const int TIMED_OUT = 124;

  public static int Run(string desktop, string cmdline, string cwd, uint timeoutMs) {
    IntPtr d = CreateDesktop(desktop, IntPtr.Zero, IntPtr.Zero, 0, GENERIC_ALL, IntPtr.Zero);
    if (d == IntPtr.Zero) throw new Exception("CreateDesktop failed: " + Marshal.GetLastWin32Error());
    IntPtr job = IntPtr.Zero;
    try {
      job = CreateJobObject(IntPtr.Zero, null);
      if (job == IntPtr.Zero) throw new Exception("CreateJobObject failed: " + Marshal.GetLastWin32Error());
      var si = new STARTUPINFO();
      si.cb = Marshal.SizeOf(si);
      si.lpDesktop = desktop;
      PROCESS_INFORMATION pi;
      if (!CreateProcess(null, cmdline, IntPtr.Zero, IntPtr.Zero, false, CREATE_NO_WINDOW | CREATE_SUSPENDED,
          IntPtr.Zero, cwd, ref si, out pi))
        throw new Exception("CreateProcess failed: " + Marshal.GetLastWin32Error());
      try {
        if (!AssignProcessToJobObject(job, pi.hProcess)) {
          int err = Marshal.GetLastWin32Error();
          // Still suspended and in no job: ended by its own handle.
          TerminateProcess(pi.hProcess, 1);
          throw new Exception("AssignProcessToJobObject failed: " + err);
        }
        ResumeThread(pi.hThread);
        if (WaitForSingleObject(pi.hProcess, timeoutMs) == WAIT_TIMEOUT) {
          TerminateJobObject(job, (uint)TIMED_OUT);
          WaitForSingleObject(pi.hProcess, 10000);
          return TIMED_OUT;
        }
        uint code;
        GetExitCodeProcess(pi.hProcess, out code);
        return (int)code;
      } finally {
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
      }
    } finally {
      if (job != IntPtr.Zero) CloseHandle(job);
      CloseDesktop(d);
    }
  }
}
