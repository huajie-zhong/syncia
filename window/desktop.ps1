# The icon and the window on a real desktop, with a second Syncia as the other laptop. It changes the firewall and what
# starts at logon, so it runs only on GitHub or a test machine. Buttons are found and pressed as a screen reader does.
param([string]$Bin, [string]$Pictures)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Tray {
  [StructLayout(LayoutKind.Sequential)] public struct Id { public uint size; public IntPtr window; public uint id; public Guid guid; }
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int l, t, r, b; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint m, IntPtr a, IntPtr b);
  [DllImport("shell32.dll")] public static extern int Shell_NotifyIconGetRect(ref Id id, out Rect r);
  public static bool There() {
    var id = new Id(); id.size = (uint)Marshal.SizeOf(id); id.window = FindWindowW("Syncia tray", null); id.id = 1; Rect r;
    return id.window != IntPtr.Zero && Shell_NotifyIconGetRect(ref id, out r) == 0;
  }
  // What the menu of the icon sends.
  public static void Choose(int what) { PostMessageW(FindWindowW("Syncia tray", null), 0x111, (IntPtr)what, IntPtr.Zero); }
}
'@
$Bin = (Resolve-Path $Bin).Path
New-Item -ItemType Directory -Force $Pictures | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
$top = Join-Path $env:TEMP "syncia-desktop-$PID"
$homes = "$top\one\home", "$top\two\home"
$roots = "$top\one\notes", "$top\two\notes"
New-Item -ItemType Directory -Force ($homes + $roots) | Out-Null
function Syncia($i) { $env:SYNCIA_HOME = $homes[$i]; & "$Bin\syncia.exe" @args 2>&1 | ForEach-Object { "$_" }; $env:SYNCIA_HOME = $homes[0] }
function Two { $env:SYNCIA_HOME = $homes[1]; Start-Process "$Bin\syncia.exe" -ArgumentList 'run', '--port', '47999' -PassThru -WindowStyle Hidden; $env:SYNCIA_HOME = $homes[0] }
function Picture($name) {
  $s = [Windows.Forms.SystemInformation]::VirtualScreen
  $b = New-Object Drawing.Bitmap $s.Width, $s.Height
  [Drawing.Graphics]::FromImage($b).CopyFromScreen($s.Location, [Drawing.Point]::Empty, $s.Size)
  $b.Save("$Pictures\$name.png")
}
function Until($what, [scriptblock]$is, $seconds = 40) {
  $start = Get-Date
  while (-not (& $is)) {
    if ((Get-Date) -gt $start.AddSeconds($seconds)) { Picture 'failed'; throw "never: $what`n$(Syncia 0 status | Out-String)`n$(Syncia 1 status | Out-String)" }
    Start-Sleep -Milliseconds 200
  }
  Write-Host ('{0,5:n1} s  {1}' -f ((Get-Date) - $start).TotalSeconds, $what)
}
$tree = [Windows.Automation.TreeScope]::Descendants
$element = [Windows.Automation.AutomationElement]
function Is($property, $value) { New-Object Windows.Automation.PropertyCondition $property, $value }
function Window { $element::RootElement.FindFirst('Children', (New-Object Windows.Automation.AndCondition (Is $element::NameProperty 'Syncia'), (Is $element::ClassNameProperty 'Window Class'))) }
function Find($name) { $w = Window; if ($w) { $w.FindFirst($tree, (Is $element::NameProperty $name)) } }
function Press($name) {
  Until "the button '$name'" { $b = Find $name; $b -and $b.Current.IsEnabled }
  (Find $name).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
$text = "$($roots[0])\a.txt", "$($roots[1])\a.txt"
try {
  # The first laptop, as a person opens it for the first time.
  "setup: $(Syncia 0 setup)"
  $window = Start-Process "$Bin\syncia-window.exe" -PassThru
  Press 'Show a code here'
  Until 'a code' { Find 'Cancel' }
  Picture 'code'
  $code = $(Window).FindAll($tree, [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ -match '^[2-9A-Z]{4}-[2-9A-Z]{4}$' } | Select-Object -First 1
  "code $code, and on the other one: $(Syncia 1 pair $code 127.0.0.1)"
  Until 'the page for a folder' { Find 'Sync this folder' }
  Picture 'add'
  "add: $(Syncia 0 add notes $roots[0]) $(Syncia 1 add notes $roots[1])"
  $two = Two
  Press 'Back'
  Until 'the window has started the icon' { [Tray]::There() }
  Press 'Start'
  Until 'safe to switch' { Find 'Safe to switch' }
  Set-Content $text[0] 'one'
  Until 'a file arrives' { Test-Path $text[1] }
  Press 'Sync now'
  Until 'safe again' { Find 'Safe to switch' }
  Picture 'safe'

  # Killed, it comes back.
  $before = (Get-Process synciad).Id
  Stop-Process -Id $before -Force
  Until 'synciad is started again' { $p = Get-Process synciad -ErrorAction SilentlyContinue; $p -and $p.Id -ne $before }
  Until 'connected again' { Find 'Safe to switch' } 60

  # Changed on both while they are apart.
  Stop-Process -Id $two.Id -Force; $two.WaitForExit()
  Until 'not connected' { Find 'Not connected' } 60
  Picture 'away'
  Set-Content $text[0] 'mine'
  Set-Content $text[1] 'the other one'
  $two = Two
  Until 'the question' { Find "Keep the other laptop's" } 90
  Start-Sleep 2
  Picture 'asks'
  Press "Keep the other laptop's"
  Until 'the answer counts' { (Get-Content $text[0]) -eq 'the other one' }
  Until 'safe after the answer' { Find 'Safe to switch' }

  # The version that lost comes back.
  Until 'it is in the old versions' { Get-ChildItem -Recurse -File "$top\one\.syncia\notes\history" -ErrorAction SilentlyContinue | Where-Object { (Get-Content $_.FullName) -eq 'mine' } } 90
  Press 'Old versions'
  Until 'the list' { Find 'Restore' }
  Picture 'old'
  Press 'Restore'
  Until 'it is restored on both' { (Get-Content $text[1]) -and (Get-Content $text[1]) -ne 'the other one' }
  Press 'Back'
  Until 'safe after that' { Find 'Safe to switch' }

  # What it costs while nothing happens.
  Start-Sleep 5
  $names = 'syncia-tray', 'syncia-window', 'synciad'
  $cpu = { $names | ForEach-Object { (Get-Process $_).TotalProcessorTime.TotalMilliseconds } }
  $a = & $cpu; Start-Sleep 20; $b = & $cpu
  0..2 | ForEach-Object { '{0}: {1:n0} ms of CPU in 20 s, {2:n1} MB of its own memory' -f $names[$_], ($b[$_] - $a[$_]), ((Get-Process $names[$_]).PrivateMemorySize64 / 1MB) }

  # A second start ends, and the bar at the bottom starts again as after a crash.
  $second = Start-Process "$Bin\syncia-window.exe" -PassThru
  Until 'only one window' { $second.HasExited }
  Stop-Process -Name explorer -Force
  Until 'the icon is back' { [Tray]::There() } 60
  # Stop, start and quit in the menu of the icon.
  [Tray]::Choose(3)
  Until 'stopped' { (Find 'Syncia is not running') -and -not (Get-Process synciad -ErrorAction SilentlyContinue) }
  Start-Sleep 8
  if (Get-Process synciad -ErrorAction SilentlyContinue) { throw 'it was started again although a person stopped it' }
  Picture 'stopped'
  [Tray]::Choose(4)
  Until 'started' { Find 'Safe to switch' } 60
  [Tray]::Choose(5)
  Until 'all is gone' { -not (Get-Process synciad, syncia-tray -ErrorAction SilentlyContinue) }
  $window.CloseMainWindow() | Out-Null
  Until 'the window is closed' { $window.HasExited }
  'all passed'
} finally {
  # Only what runs from this folder.
  Get-Process syncia, synciad, syncia-tray, syncia-window -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Bin\*" } | Stop-Process -Force
}
