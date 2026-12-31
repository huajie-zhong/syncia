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
  public static Rect Where() {
    var id = new Id(); id.size = (uint)Marshal.SizeOf(id); id.window = FindWindowW("Syncia tray", null); id.id = 1; Rect r;
    Shell_NotifyIconGetRect(ref id, out r); return r;
  }
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageTimeoutW(IntPtr w, uint m, IntPtr a, string b, uint f, uint t, out IntPtr r);
  // Windows says so when a person chooses dark or light.
  public static void Colours() { IntPtr r; SendMessageTimeoutW((IntPtr)0xffff, 0x1a, IntPtr.Zero, "ImmersiveColorSet", 2, 1000, out r); }
  // What Windows sends when a person clicks on the icon.
  public static void Click() { PostMessageW(FindWindowW("Syncia tray", null), 0x8001, IntPtr.Zero, (IntPtr)0x400); }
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
function Like($start) { $w = Window; if ($w) { $w.FindAll($tree, (Is $element::ControlTypeProperty ([Windows.Automation.ControlType]::Button))) | Where-Object { $_.Current.Name -like "$start*" } | Select-Object -First 1 } }
function Press($name) {
  Until "the button '$name'" { $b = Find $name; $b -and $b.Current.IsEnabled }
  (Find $name).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
# While a file is replaced it is not there for a moment.
function Text($at) { Get-Content $at -ErrorAction SilentlyContinue }
$name = [Net.Dns]::GetHostName()
$text = "$($roots[0])\a.txt", "$($roots[1])\a.txt"
try {
  # The first laptop, as a person opens it for the first time.
  "setup: $(Syncia 0 setup)"
  $window = Start-Process "$Bin\syncia-window.exe" -ArgumentList '--stay' -PassThru
  Press 'Show a code here'
  Until 'a code' { Find 'Cancel' }
  Picture 'code'
  $code = $(Window).FindAll($tree, [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ -match '^[2-9A-Z]{4}-[2-9A-Z]{4}$' } | Select-Object -First 1
  "code $code, and on the other one: $(Syncia 1 pair $code 127.0.0.1)"
  Until 'the page for a folder' { Find 'Sync this folder' }
  Picture 'add'
  "add: $(Syncia 0 add notes $roots[0]) $(Syncia 1 add notes $roots[1])"
  $two = Two
  Press 'Close'
  Until 'the window has started the icon' { [Tray]::There() }
  Press 'Start'
  Until 'safe to switch' { Find 'Safe to switch' }
  Set-Content $text[0] 'one'
  Until 'a file arrives' { Test-Path $text[1] }
  Press 'Sync now'
  Until 'safe again' { Find 'Safe to switch' }
  Until 'the file is listed' { Find 'a.txt, notes' }
  Picture 'safe'

  # Killed, it comes back.
  $before = (Get-Process synciad).Id
  Stop-Process -Id $before -Force
  Until 'synciad is started again' { $p = Get-Process synciad -ErrorAction SilentlyContinue; $p -and $p.Id -ne $before }
  Until 'connected again' { Find 'Safe to switch' } 60

  # Changed on both while they are apart.
  Stop-Process -Id $two.Id -Force; $two.WaitForExit()
  Until 'not connected' { Find "$name is away" } 60
  Set-Content $text[0] 'mine'
  Set-Content $text[1] 'the other one'
  Until 'one file waits' { Find '1 file goes over when it is back.' }
  Start-Sleep 2
  Picture 'away'
  $two = Two
  Until 'the question' { Find 'Which a.txt?' } 90
  Start-Sleep 2
  Picture 'asks'
  Press "Keep this one, $name"
  Until 'the answer counts' { (Text $text[0]) -eq 'the other one' }
  Until 'safe after the answer' { Find 'Safe to switch' }

  # The version that lost comes back.
  Until 'it is in the old versions' { Get-ChildItem -Recurse -File "$top\one\.syncia\notes\history" -ErrorAction SilentlyContinue | Where-Object { (Text $_.FullName) -eq 'mine' } } 90
  Press 'a.txt, notes'
  Until 'its old versions' { Like 'Bring this one back' }
  Picture 'old'
  Press (Like 'Bring this one back').Current.Name
  Until 'it is restored on both' { $t = Text $text[1]; $t -and $t -ne 'the other one' }
  Press 'Undo'
  Until 'and undone on both' { (Text $text[1]) -eq 'the other one' }
  Until 'safe after that' { Find 'Safe to switch' }

  # What it costs while nothing happens.
  Start-Sleep 5
  $names = 'syncia-tray', 'syncia-window', 'synciad'
  $cpu = { $names | ForEach-Object { (Get-Process $_).TotalProcessorTime.TotalMilliseconds } }
  $a = & $cpu; Start-Sleep 20; $b = & $cpu
  0..2 | ForEach-Object { '{0}: {1:n0} ms of CPU in 20 s, {2:n1} MB of its own memory' -f $names[$_], ($b[$_] - $a[$_]), ((Get-Process $names[$_]).PrivateMemorySize64 / 1MB) }

  # A click on the icon closes the window, and the next one opens it: dark now, above the icon, and in front.
  [Tray]::Click()
  Until 'a click closes the window' { $window.HasExited }
  $colours = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
  'AppsUseLightTheme', 'SystemUsesLightTheme' | ForEach-Object { New-ItemProperty $colours $_ -Value 0 -PropertyType DWord -Force | Out-Null }
  [Tray]::Colours()
  Start-Sleep 3
  $clicked = Get-Date
  [Tray]::Click()
  while (-not (Window)) { if ((Get-Date) -gt $clicked.AddSeconds(20)) { Picture 'failed'; throw 'a click opens no window' }; Start-Sleep -Milliseconds 10 }
  '{0:n0} ms from the click to the window' -f ((Get-Date) - $clicked).TotalMilliseconds
  Until 'it knows how things are' { Find 'Safe to switch' }
  Start-Sleep 2
  Picture 'dark'
  $r = (Window).Current.BoundingRectangle; $i = [Tray]::Where(); $free = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  "the window: $r, the icon: $($i.l) $($i.t) $($i.r) $($i.b), free: $free"
  if ($r.Left -lt $free.Left -or $r.Top -lt $free.Top -or $r.Right -gt $free.Right -or $r.Bottom -gt $free.Bottom) { throw 'the window is not where there is room' }
  # Who goes on with another program does not want it any more.
  $other = Start-Process notepad -PassThru
  Until 'another window is there' { $other.Refresh(); $other.MainWindowHandle -ne 0 }
  [Tray]::SetForegroundWindow($other.MainWindowHandle) | Out-Null
  Until 'it closes by itself' { -not (Get-Process syncia-window -ErrorAction SilentlyContinue) }
  Stop-Process -Id $other.Id
  $window = Start-Process "$Bin\syncia-window.exe" -ArgumentList '--stay' -PassThru
  Until 'open again' { Find 'Safe to switch' }
  # The bar at the bottom starts again as after a crash.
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
  Start-Process "$Bin\syncia-window.exe"
  Until 'the window is closed' { $window.HasExited }
  'all passed'
} finally {
  # Only what runs from this folder.
  Get-Process syncia, synciad, syncia-tray, syncia-window -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Bin\*" } | Stop-Process -Force
}
