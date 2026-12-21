if (-not ('TowavueUpdatePaths' -as [type])) {
    # Expand existing DOS aliases before comparing roots or inventory names. The
    # synchronous read-only API retains no handle or pointer after this call.
    Add-Type @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
public static class TowavueUpdatePaths {
    public static System.IO.FileStream OpenTarget(string path, System.IO.FileShare share) {
        // A freshly reopened app briefly maps its EXE/DLLs before its startup
        // gate can see the active helper and exit. Keep the same access/share
        // requirements; only transient sharing violations receive a bounded wait.
        var elapsed = System.Diagnostics.Stopwatch.StartNew();
        for (;;) {
            try { return System.IO.File.Open(path, System.IO.FileMode.Open, System.IO.FileAccess.ReadWrite, share); }
            catch (System.IO.IOException error) {
                if ((error.HResult & 0xffff) != 32 || elapsed.ElapsedMilliseconds >= 5000) throw;
                System.Threading.Thread.Sleep(50);
            }
        }
    }
    // Test the leaf and each ancestor on every call, including absent leaves.
    // Missing paths are allowed for prospective targets. All other lookup
    // errors fail closed. No verification is reused across mutation boundaries.
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    private static extern uint GetFileAttributesW(string path);
    public static bool Inspect(string path) { return Inspect(path, null); }
    public static void CheckInventoryFile(string path, string name) { Inspect(path, name); }
    private static bool Inspect(string path, string requiredFile) {
        bool found = false;
        for (string current = path; current != null; current = Path.GetDirectoryName(current)) {
            uint flags = GetFileAttributesW(current);
            if (flags == UInt32.MaxValue) {
                int code = Marshal.GetLastWin32Error();
                if (code == 2 || code == 3) {
                    if (requiredFile != null) throw new FileNotFoundException("Missing update file: " + requiredFile);
                    continue;
                }
                throw new Win32Exception(code);
            }
            if ((flags & (uint)FileAttributes.ReparsePoint) != 0)
                throw new IOException("Update paths must not traverse reparse points.");
            if (current == path) {
                if (requiredFile != null && (flags & (uint)FileAttributes.Directory) != 0)
                    throw new IOException("Missing update file: " + requiredFile);
                found = true;
            }
            else if ((flags & (uint)FileAttributes.Directory) == 0)
                throw new IOException("Update path ancestor is not a directory.");
        }
        return found;
    }

    private static string InventoryPath(string root, string name) {
        string path = Path.Combine(root, name.Replace('/', '\\'));
        CheckInventoryFile(path, name);
        if (!String.Equals(Expand(path), path, StringComparison.OrdinalIgnoreCase))
            throw new IOException("Update inventory uses a short-name alias.");
        return path;
    }
    private static bool Matches(FileStream file, long size, string hash) {
        if (file.Length != size) return false;
        using (var sha = System.Security.Cryptography.SHA256.Create()) {
            return String.Equals(BitConverter.ToString(sha.ComputeHash(file)).Replace("-", ""),
                hash, StringComparison.OrdinalIgnoreCase);
        }
    }

    // PowerShell validates inventory names, duplicates and lengths before
    // handing this method immutable batches. Limit concurrent reads on HDDs
    // and report the first failure in input order, independently of scheduling.
    private static void RunBatch(int count, int limit, Action<int> verify) {
        var errors = new Exception[count];
        var options = new System.Threading.Tasks.ParallelOptions { MaxDegreeOfParallelism = Math.Min(limit, Environment.ProcessorCount) };
        System.Threading.Tasks.Parallel.For(0, count, options, (i, loop) => {
            try { verify(i); }
            catch (Exception error) {
                errors[i] = error;
                // Finish lower indices but avoid starting further copies after
                // failures such as an exhausted destination volume.
                loop.Break();
            }
        });
        foreach (var error in errors) if (error != null) throw error;
    }

    public static void VerifyBatch(string root, string[] names, long[] sizes, string[] hashes, bool installed) {
        RunBatch(names.Length, 16, i => {
            string path = InventoryPath(root, names[i]);
            // The planning pass never writes. Test exclusive access and hash
            // the very same installed object, avoiding another open per file.
            using (var file = installed ? OpenTarget(path, FileShare.None) : File.OpenRead(path)) {
                if (!Matches(file, sizes[i], hashes[i]))
                    throw new IOException("Update file differs from its recorded bytes; preserve the replacement: " + names[i]);
            }
        });
    }

    // Each pair has its own private, create-only destination. No worker
    // publishes a file or invokes PowerShell. Join before writing the journal.
    public static void Stage(string[] sources, string[] destinations, long[] sizes,
        string[] hashes, Action<string,string> copy) {
        RunBatch(sources.Length, 4, i => {
            Inspect(sources[i]);
            Inspect(destinations[i]);
            copy(sources[i], destinations[i]);
            using (var file = File.Open(destinations[i], FileMode.Open, FileAccess.ReadWrite, FileShare.None)) {
                if (!Matches(file, sizes[i], hashes[i]))
                    throw new IOException("Update copy differs from expected bytes.");
                file.Flush(true);
            }
        });
    }

    // Only Apply entries with identical before/after records enter this path.
    // Verify the same absence of publication/retirement markers as for changes.
    // Hold every target through publication, or unwind the whole batch on error.
    public static void HoldUnchanged(string root, string journal, int[] indices, string[] names,
        long[] sizes, string[] hashes, System.Collections.Generic.List<IDisposable> held) {
        var opened = new FileStream[names.Length];
        try {
            RunBatch(names.Length, 16, i => {
                string prefix = Path.Combine(journal, indices[i].ToString(System.Globalization.CultureInfo.InvariantCulture));
                if (Inspect(prefix + ".published") || Inspect(prefix + ".apply-retired") || Inspect(prefix + ".rollback-retired"))
                    throw new IOException("Update transaction was already used; prepare a new one.");
                string path = InventoryPath(root, names[i]);
                opened[i] = OpenTarget(path, FileShare.Delete);
                if (!Matches(opened[i], sizes[i], hashes[i]))
                    throw new IOException("Update target has an unknown state; preserve it: " + names[i]);
            });
            held.AddRange(opened);
        } catch {
            foreach (var file in opened) if (file != null) file.Dispose();
            throw;
        }
    }

    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    private static extern uint GetLongPathNameW(string path, StringBuilder output, uint size);
    public static string Expand(string path) {
        var output = new StringBuilder(Math.Max(512, path.Length + 1));
        uint length = GetLongPathNameW(path, output, (uint)output.Capacity);
        if (length == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        if (length >= output.Capacity) {
            if (length > 32768) throw new ArgumentException("Update path is too long.");
            output.EnsureCapacity((int)length);
            length = GetLongPathNameW(path, output, (uint)output.Capacity);
            if (length == 0 || length >= output.Capacity) throw new IOException("Update path expansion failed.");
        }
        return output.ToString();
    }
}
'@
}
function Assert-LocalRoot([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:[\\/]' -or $Path.TrimEnd('\','/').Length -le 2) { throw 'Use an absolute dedicated local directory.' }
}
function Assert-LocalPath([string]$Path) {
    Assert-LocalRoot $Path
    [void][TowavueUpdatePaths]::Inspect($Path)
}
function Assert-Name([string]$Name) {
    if ($Name -notmatch '^[A-Za-z0-9_.-][A-Za-z0-9_./+~-]*$') { throw 'Unsafe update inventory name.' }
    foreach ($part in $Name.Split('/')) {
        if (-not $part -or $part.EndsWith('.') -or $part -in @('.','..') -or
            $part -match '^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)') { throw 'Unsafe update inventory name.' }
    }
    if ($Name -in @('Uninstall.exe','towavue-install.ini','licenses/INSTALLED-FILES.json')) { throw 'Inventory claims reserved installer metadata.' }
}
function Get-Record([string]$Root,[string]$Name) {
    $path = Join-Path $Root $Name
    Assert-LocalRoot $path
    [TowavueUpdatePaths]::CheckInventoryFile($path,$Name)
    if ([TowavueUpdatePaths]::Expand($path) -ne $path) { throw 'Update inventory uses a short-name alias.' }
    $item = Get-Item -LiteralPath $path
    return [pscustomobject]@{name=$Name;bytes=$item.Length;sha256=(Get-FileHash -LiteralPath $path).Hash.ToLowerInvariant()}
}
