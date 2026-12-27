// Helper for measure.ps1. C# 5, so Windows PowerShell 5.1 can compile it.
// Writes only below the temporary folder it is given.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using Microsoft.Win32.SafeHandles;

public static class Probe
{
    const uint GENERIC_READ = 0x80000000, GENERIC_WRITE = 0x40000000;
    const uint SHARE_ALL = 7, OPEN_EXISTING = 3, BACKUP_SEMANTICS = 0x02000000;
    const uint MOVE_REPLACE = 1;
    const int ERROR_SHARING_VIOLATION = 32, ERROR_ACCESS_DENIED = 5, ERROR_NOTIFY_ENUM_DIR = 1022;

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr sec, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool MoveFileExW(string from, string to, uint flags);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool ReadDirectoryChangesExW(SafeFileHandle dir, IntPtr buf, int len, bool subtree, uint filter, out int returned, IntPtr overlapped, IntPtr routine, int infoClass);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool FlushFileBuffers(SafeFileHandle h);
    [DllImport("ntdll.dll")]
    static extern int NtFlushBuffersFileEx(SafeFileHandle h, uint flags, IntPtr parameters, uint size, IntPtr[] status);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr FindFirstFileExW(string name, int level, out FindData data, int search, IntPtr filter, int flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool FindNextFileW(IntPtr h, out FindData data);
    [DllImport("kernel32.dll")]
    static extern bool FindClose(IntPtr h);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode, Pack = 4)]
    struct FindData
    {
        public uint attributes;
        public long created, accessed, written;
        public uint sizeHigh, sizeLow, reserved0, reserved1;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string name;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 14)] public string shortName;
    }

    // CPU seconds used by the whole machine so far.
    public static double MachineCpu()
    {
        long idle, kernel, user;
        GetSystemTimes(out idle, out kernel, out user);
        return (kernel - idle + user) / 1e7;
    }

    static byte[] Body(int seed, int size)
    {
        byte[] b = new byte[size];
        new Random(seed).NextBytes(b);
        return b;
    }

    static string Name(string dir, int i)
    {
        return Path.Combine(dir, "d" + (i % 50), "f" + i + ".txt");
    }

    public static void Dirs(string dir)
    {
        for (int i = 0; i < 50; i++) Directory.CreateDirectory(Path.Combine(dir, "d" + i));
    }

    static void Parallel(int threads, int n, Action<int> work)
    {
        int next = -1;
        Exception failed = null;
        Thread[] pool = new Thread[threads];
        for (int t = 0; t < threads; t++)
        {
            pool[t] = new Thread(delegate()
            {
                try
                {
                    int i;
                    while ((i = Interlocked.Increment(ref next)) < n) work(i);
                }
                catch (Exception e) { failed = e; }
            });
            pool[t].Start();
        }
        foreach (Thread t in pool) t.Join();
        if (failed != null) throw failed;
    }

    static string Timed(string label, int n, Action work)
    {
        double cpu = MachineCpu();
        Stopwatch w = Stopwatch.StartNew();
        work();
        w.Stop();
        return string.Format("{0}: {1} ms, {2:F3} ms per file, machine CPU {3:F2} s",
            label, w.ElapsedMilliseconds, (double)w.ElapsedMilliseconds / n, MachineCpu() - cpu);
    }

    public static string Create(string dir, int n, int size, int threads, int seed)
    {
        Dirs(dir);
        return Timed("create " + n + " files, " + threads + " threads", n, delegate()
        {
            Parallel(threads, n, delegate(int i) { File.WriteAllBytes(Name(dir, i), Body(seed + i, size)); });
        });
    }

    public static string ReadHash(string label, string dir, int n, int threads)
    {
        return Timed(label + ", " + threads + " threads", n, delegate()
        {
            Parallel(threads, n, delegate(int i)
            {
                using (SHA256 h = SHA256.Create()) h.ComputeHash(File.ReadAllBytes(Name(dir, i)));
            });
        });
    }

    // Replace n files. aside: old file is moved away first. Otherwise the new one is renamed over it.
    public static string Replace(string dir, string work, int n, int size, int threads, bool aside)
    {
        Directory.CreateDirectory(work);
        int retries = 0, failed = 0;
        double[] gap = new double[n];
        string line = Timed((aside ? "move aside + place" : "rename over") + ", " + threads + " threads", n, delegate()
        {
            Parallel(threads, n, delegate(int i)
            {
                string target = Name(dir, i), temp = Path.Combine(work, "n" + i), old = Path.Combine(work, "o" + i);
                File.WriteAllBytes(temp, Body(900000 + i, size));
                Stopwatch w = Stopwatch.StartNew();
                if (aside && !Move(target, old, 0, ref retries)) { Interlocked.Increment(ref failed); return; }
                if (!Move(temp, target, aside ? 0 : MOVE_REPLACE, ref retries)) Interlocked.Increment(ref failed);
                gap[i] = w.Elapsed.TotalMilliseconds;
            });
        });
        Array.Sort(gap);
        return line + string.Format(", retries {0}, failed {1}, swap ms p50 {2:F3} p99 {3:F3} max {4:F1}",
            retries, failed, gap[n / 2], gap[n * 99 / 100], gap[n - 1]);
    }

    static bool Move(string from, string to, uint flags, ref int retries)
    {
        for (int attempt = 0; attempt < 50; attempt++)
        {
            if (MoveFileExW(from, to, flags)) return true;
            int e = Marshal.GetLastWin32Error();
            if (e != ERROR_SHARING_VIOLATION && e != ERROR_ACCESS_DENIED) return false;
            Interlocked.Increment(ref retries);
            Thread.Sleep(5);
        }
        return false;
    }

    // What happens to a file that another program holds open, for three ways of opening it.
    public static string OpenTargets(string dir)
    {
        StringBuilder s = new StringBuilder("replace a file held open:");
        FileShare[] shares = { FileShare.Read, FileShare.ReadWrite, FileShare.ReadWrite | FileShare.Delete };
        string[] names = { "share read", "share read+write", "share all" };
        for (int i = 0; i < 3; i++)
        {
            string f = Path.Combine(dir, "held" + i), n = f + ".new", o = f + ".old";
            File.WriteAllText(f, "old");
            File.WriteAllText(n, "new");
            using (new FileStream(f, FileMode.Open, FileAccess.Read, shares[i]))
            {
                int over = MoveFileExW(n, f, MOVE_REPLACE) ? 0 : Marshal.GetLastWin32Error();
                if (over == 0) File.WriteAllText(n, "new");
                int aside = MoveFileExW(f, o, 0) ? 0 : Marshal.GetLastWin32Error();
                s.AppendFormat(" [{0}: rename over {1}, move aside {2}]", names[i], over == 0 ? "ok" : "error " + over, aside == 0 ? "ok" : "error " + aside);
            }
        }
        return s.ToString();
    }

    // Rename a directory while a file below it is open.
    public static string RenameDir(string dir)
    {
        string a = Path.Combine(dir, "ra"), b = Path.Combine(dir, "rb");
        Directory.CreateDirectory(a);
        File.WriteAllText(Path.Combine(a, "x"), "x");
        string r;
        using (new FileStream(Path.Combine(a, "x"), FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            r = MoveFileExW(a, b, 0) ? "ok" : "error " + Marshal.GetLastWin32Error();
        string free = Directory.Exists(a) ? (MoveFileExW(a, b, 0) ? "ok" : "error " + Marshal.GetLastWin32Error()) : "ok";
        return "rename directory with an open file inside: " + r + "; after closing: " + free;
    }

    public static string Flush(string dir)
    {
        List<double> big = new List<double>();
        byte[] body = Body(1, 4 << 20);
        for (int i = 0; i < 30; i++)
        {
            string f = Path.Combine(dir, "flush" + i);
            using (FileStream s = new FileStream(f, FileMode.Create, FileAccess.Write, FileShare.None, 4096))
            {
                s.Write(body, 0, body.Length);
                s.Flush();
                Stopwatch w = Stopwatch.StartNew();
                if (!FlushFileBuffers(s.SafeFileHandle)) throw new Win32Exception();
                big.Add(w.Elapsed.TotalMilliseconds);
            }
        }
        big.Sort();
        string result = string.Format("flush a 4 MB file: ms p50 {0:F1} p90 {1:F1} max {2:F1}", big[15], big[27], big[29]);
        foreach (bool noSync in new bool[] { true, false })
        {
            List<double> small = new List<double>();
            int bad = 0;
            for (int i = 0; i < (noSync ? 1000 : 200); i++)
            {
                using (FileStream s = new FileStream(Path.Combine(dir, "small" + noSync + i), FileMode.Create, FileAccess.Write))
                {
                    s.Write(body, 0, 3000);
                    s.Flush();
                    Stopwatch w = Stopwatch.StartNew();
                    if (noSync) { if (NtFlushBuffersFileEx(s.SafeFileHandle, 2, IntPtr.Zero, 0, new IntPtr[2]) != 0) bad++; }
                    else if (!FlushFileBuffers(s.SafeFileHandle)) bad++;
                    small.Add(w.Elapsed.TotalMilliseconds);
                }
            }
            small.Sort();
            result += string.Format("\n{0}: ms p50 {1:F2} p99 {2:F2}, errors {3}",
                noSync ? "small file, flush without device sync" : "small file, full flush", small[small.Count / 2], small[small.Count * 99 / 100], bad);
        }
        return result;
    }

    public class Watcher
    {
        public int Overflows, Events, NoParent;
        public string Error = "";
        public Dictionary<string, long> Seen = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
        readonly SafeFileHandle dir;
        readonly Thread thread;
        readonly int size;

        public Watcher(string path, int bufferBytes)
        {
            size = bufferBytes;
            dir = CreateFileW(path, 1, SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, BACKUP_SEMANTICS, IntPtr.Zero);
            if (dir.IsInvalid) throw new Win32Exception();
            thread = new Thread(Loop);
            thread.IsBackground = true;
            thread.Start();
            Thread.Sleep(200);
        }

        void Loop()
        {
            IntPtr buf = Marshal.AllocHGlobal(size);
            while (true)
            {
                int got;
                // name, directory name, attributes, size, last write, creation; class 2 = extended
                bool ok = ReadDirectoryChangesExW(dir, buf, size, true, 0x5F, out got, IntPtr.Zero, IntPtr.Zero, 2);
                long now = Stopwatch.GetTimestamp();
                int e = ok ? 0 : Marshal.GetLastWin32Error();
                if (!ok && e != ERROR_NOTIFY_ENUM_DIR) { Error = "error " + e; return; }
                if (!ok || got == 0) { Overflows++; continue; }
                int at = 0;
                bool stop = false;
                lock (Seen)
                {
                    while (true)
                    {
                        int next = Marshal.ReadInt32(buf, at);
                        if (Marshal.ReadInt64(buf, at + 72) == 0) NoParent++;
                        string name = Marshal.PtrToStringUni(new IntPtr(buf.ToInt64() + at + 84), Marshal.ReadInt32(buf, at + 80) / 2);
                        Events++;
                        Seen[name] = now;
                        if (name == "stop") stop = true;
                        if (next == 0) break;
                        at += next;
                    }
                }
                if (stop) { Marshal.FreeHGlobal(buf); dir.Dispose(); return; }
            }
        }

        public bool Has(string name) { lock (Seen) return Seen.ContainsKey(name); }
        public void Forget(string name) { lock (Seen) Seen.Remove(name); }
        public double WaitMs(string name, int limitMs)
        {
            Stopwatch w = Stopwatch.StartNew();
            while (w.ElapsedMilliseconds < limitMs) { if (Has(name)) return w.Elapsed.TotalMilliseconds; Thread.Sleep(1); }
            return -1;
        }
        public void Stop(string root) { File.WriteAllText(Path.Combine(root, "stop"), ""); thread.Join(5000); }
    }

    // Three operations per file from four threads: create, rename, append.
    public static string Watch(string dir, int files, int bufferBytes)
    {
        Dirs(dir);
        Watcher w = new Watcher(dir, bufferBytes);
        string line = Timed("watch: " + files * 3 + " operations", files, delegate()
        {
            Parallel(4, files, delegate(int i)
            {
                string f = Name(dir, i);
                File.WriteAllText(f + ".tmp", "x");
                int ignored = 0;
                Move(f + ".tmp", f, 0, ref ignored);
                File.AppendAllText(f, "y");
            });
        });
        Thread.Sleep(1500);
        int missed = 0;
        for (int i = 0; i < files; i++) if (!w.Has(Name(dir, i).Substring(dir.Length + 1))) missed++;
        line += string.Format(", buffer {0} KB, events {1}, overflows {2}, files never reported {3}, events without parent id {4} {5}",
            bufferBytes / 1024, w.Events, w.Overflows, missed, w.NoParent, w.Error);

        // A program that writes and keeps the file open.
        string held = Path.Combine(dir, "heldopen");
        double during, onClose;
        using (FileStream s = new FileStream(held, FileMode.Create, FileAccess.Write, FileShare.ReadWrite))
        {
            w.WaitMs("heldopen", 1000);
            Thread.Sleep(300);
            w.Forget("heldopen");
            s.Write(new byte[5000], 0, 5000);
            s.Flush();
            during = w.WaitMs("heldopen", 3000);
            w.Forget("heldopen");
        }
        onClose = w.WaitMs("heldopen", 3000);
        w.Stop(dir);
        return line + string.Format("\nwrite through a handle kept open: reported after {0:F0} ms (-1 = not within 3 s); after closing: {1:F0} ms", during, onClose);
    }

    public class Count
    {
        public long Files, Dirs, Bytes, WorktreeFiles, WorktreeBytes, Worktrees, Git, Submodules, Lfs, Reftable, Denied, Links, Small;
        public int Deepest;
    }

    // Lists names, sizes and dates. Opens no file.
    public static string List(string root, string[] ignore, int seconds)
    {
        HashSet<string> skip = new HashSet<string>(ignore, StringComparer.OrdinalIgnoreCase);
        Count c = new Count();
        double cpu = MachineCpu();
        double own = Process.GetCurrentProcess().TotalProcessorTime.TotalSeconds;
        Stopwatch w = Stopwatch.StartNew();
        Stack<KeyValuePair<string, bool>> todo = new Stack<KeyValuePair<string, bool>>();
        todo.Push(new KeyValuePair<string, bool>(@"\\?\" + root, false));
        bool cut = false;
        while (todo.Count > 0)
        {
            if (w.Elapsed.TotalSeconds > seconds) { cut = true; break; }
            KeyValuePair<string, bool> d = todo.Pop();
            FindData f;
            IntPtr h = FindFirstFileExW(d.Key + @"\*", 1, out f, 0, IntPtr.Zero, 2);
            if (h == new IntPtr(-1)) { c.Denied++; continue; }
            do
            {
                if (f.name == "." || f.name == "..") continue;
                bool dir = (f.attributes & 16) != 0, link = (f.attributes & 1024) != 0;
                if (link) { c.Links++; continue; }
                string full = d.Key + @"\" + f.name;
                if (!dir)
                {
                    long size = ((long)f.sizeHigh << 32) + f.sizeLow;
                    c.Files++; c.Bytes += size;
                    if (size < 16384) c.Small++;
                    if (d.Value) { c.WorktreeFiles++; c.WorktreeBytes += size; }
                    if (full.Length - 4 > c.Deepest) c.Deepest = full.Length - 4;
                    continue;
                }
                if (skip.Contains(f.name)) continue;
                c.Dirs++;
                bool git = d.Key.EndsWith(@"\.git", StringComparison.OrdinalIgnoreCase);
                if (f.name == ".git") c.Git++;
                if (git && f.name == "modules") c.Submodules++;
                if (git && f.name == "lfs") c.Lfs++;
                if (git && f.name == "reftable") c.Reftable++;
                bool agent = d.Key.EndsWith(@"\.claude\worktrees", StringComparison.OrdinalIgnoreCase);
                if (agent) c.Worktrees++;
                todo.Push(new KeyValuePair<string, bool>(full, d.Value || agent));
            } while (FindNextFileW(h, out f));
            FindClose(h);
        }
        return string.Format("list{0}: {1:F1} s, own CPU {2:F1} s, machine CPU {3:F1} s\nfiles {4}, under 16 KB {5}, directories {6}, {7:F2} GB, longest path {8}, links {9}, denied {10}\nagent worktrees {11} with {12} files, {13:F2} GB\ngit folders {14}, with submodules {15}, LFS {16}, reftable {17}",
            cut ? " (stopped at the time limit)" : "", w.Elapsed.TotalSeconds,
            Process.GetCurrentProcess().TotalProcessorTime.TotalSeconds - own, MachineCpu() - cpu,
            c.Files, c.Small, c.Dirs, c.Bytes / 1e9, c.Deepest, c.Links, c.Denied,
            c.Worktrees, c.WorktreeFiles, c.WorktreeBytes / 1e9, c.Git, c.Submodules, c.Lfs, c.Reftable);
    }
}
