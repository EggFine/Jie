# What the memory of the waiting program is made of, by the library it belongs to.
. "$PSScriptRoot\hands.ps1"
Add-Type @'
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices;
public static class Mem {
  [StructLayout(LayoutKind.Sequential)] struct Info { public IntPtr Base; public IntPtr AllocBase; public uint AllocProtect; public uint Part; public IntPtr Size; public uint State; public uint Protect; public uint Type; public uint Pad; }
  [StructLayout(LayoutKind.Sequential)] struct Ex { public IntPtr At; public IntPtr Flags; }
  [DllImport("kernel32.dll")] static extern IntPtr VirtualQueryEx(IntPtr p, IntPtr at, out Info i, IntPtr n);
  [DllImport("psapi.dll")] static extern bool QueryWorkingSetEx(IntPtr p, [In, Out] Ex[] v, int n);
  public static List<string> Of(Process p) {
    var names = new Dictionary<long, string>();
    foreach (ProcessModule m in p.Modules) names[m.BaseAddress.ToInt64()] = m.ModuleName.ToLower();
    var all = new Dictionary<string, long[]>(); long at = 0; Info i;
    while (VirtualQueryEx(p.Handle, new IntPtr(at), out i, new IntPtr(Marshal.SizeOf(typeof(Info)))) != IntPtr.Zero) {
      long size = i.Size.ToInt64(); if (size <= 0) break;
      if (i.State == 0x1000 && size < (1L << 32)) {
        string name; if (!names.TryGetValue(i.AllocBase.ToInt64(), out name)) name = i.Type == 0x20000 ? "(own)" : i.Type == 0x40000 ? "(mapped)" : "(image)";
        int n = (int)(size / 4096); var v = new Ex[n]; for (int k = 0; k < n; k++) v[k].At = new IntPtr(at + k * 4096L);
        QueryWorkingSetEx(p.Handle, v, n * Marshal.SizeOf(typeof(Ex)));
        if (!all.ContainsKey(name)) all[name] = new long[2];
        foreach (var e in v) { long f = e.Flags.ToInt64(); if ((f & 1) != 0) { all[name][0] += 4; if ((f >> 15 & 1) == 0) all[name][1] += 4; } }
      }
      at = i.Base.ToInt64() + size;
    }
    var rows = new List<KeyValuePair<string, long[]>>(all); rows.Sort((a, b) => b.Value[0].CompareTo(a.Value[0]));
    var said = new List<string>(); foreach (var r in rows) if (r.Value[0] > 0) said.Add(r.Value[0] + " KB, its own " + r.Value[1] + " KB, " + r.Key);
    return said;
  }
}
'@
$conf = "$env:APPDATA\jie\jie.conf"; New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null
"guided = yes`nseen_help = yes`nlanguage = zh`n" | Set-Content -NoNewline $conf
$p = Jie; Wait-Ms 4000; $p.Refresh(); "MEMORY waiting $([int]($p.WorkingSet64/1KB)) KB, private $([int]($p.PrivateMemorySize64/1KB)) KB"
[Mem]::Of($p) | ForEach-Object { "MEMORY $_" }
Tell quit; Remove-Item $conf
