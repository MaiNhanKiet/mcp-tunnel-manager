# MCP Tunnel Manager QuickStart: WinForms, works with Windows PowerShell 5.1, no Node/Rust for the GUI.
# Node, Supergateway and ngrok are installed on demand into the selected directory.
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
# C# event handlers safely queue process output without touching a PowerShell runspace on IO threads.
Add-Type -ReferencedAssemblies @('System.dll') -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.Diagnostics;
public sealed class McpProcessOutput {
    public ConcurrentQueue<string> Queue = new ConcurrentQueue<string>();
    public void Attach(Process process, string name) {
        DataReceivedEventHandler handler = (sender, evt) => {
            if (!String.IsNullOrEmpty(evt.Data)) Queue.Enqueue("[" + name + "] " + evt.Data);
        };
        process.OutputDataReceived += handler;
        process.ErrorDataReceived += handler;
    }
}
'@
$ErrorActionPreference = 'Stop'
$script:appHome = Join-Path $env:LOCALAPPDATA 'MCP-Tunnel-Manager'
New-Item -ItemType Directory -Force -Path $script:appHome | Out-Null
$script:configFile = Join-Path $script:appHome 'quickstart.json'
$script:rootProject = Split-Path -Parent $PSScriptRoot
$script:gateway = $null
$script:tunnel = $null
$script:publicUrl = ''
$script:logCapture = New-Object McpProcessOutput
$script:messages = New-Object 'System.Collections.Generic.List[string]'
$script:installProcess = $null
$script:installLog = Join-Path $script:appHome 'installer-output.txt'

if (Test-Path $script:configFile) {
    $script:cfg = Get-Content -LiteralPath $script:configFile -Raw | ConvertFrom-Json
} else {
    $script:cfg = [pscustomobject]@{
        installDir = (Join-Path $script:appHome 'tools')
        gatewayPort = 8000
        profiles = @([pscustomobject]@{
            id = 'solidcraft-example'; name = 'SolidCraft (example)'; slug = 'solidcraft'; kind = 'stdio'
            command = 'solidcraft-cli'; args = @('mcp','--connect','127.0.0.1:27878'); url = ''; enabled = $false
        })
    }
}
function Save-Config { $script:cfg | ConvertTo-Json -Depth 30 | Set-Content -LiteralPath $script:configFile -Encoding UTF8 }
function Add-Log([string]$line) {
    if ([string]::IsNullOrWhiteSpace($line)) { return }
    $row = ('[' + (Get-Date -Format HH:mm:ss) + '] ' + $line)
    $script:messages.Add($row)
    if ($script:messages.Count -gt 500) { $script:messages.RemoveAt(0) }
    if ($script:logBox) { $script:logBox.AppendText($row + [Environment]::NewLine) }
}
function Find-Tool([string]$name) {
    $base = $script:cfg.installDir
    if ($name -eq 'node') {
        $p = Join-Path $base 'node\node.exe'
        if (Test-Path $p) { return $p }
        $cmd = Get-Command node.exe -ErrorAction SilentlyContinue
        if ($cmd) { return $cmd.Source }
    }
    if ($name -eq 'ngrok') {
        $p = Join-Path $base 'ngrok\ngrok.exe'
        if (Test-Path $p) { return $p }
        $cmd = Get-Command ngrok.exe -ErrorAction SilentlyContinue
        if ($cmd) { return $cmd.Source }
    }
    if ($name -eq 'supergateway') {
        $pkg = Join-Path $base 'supergateway\node_modules\supergateway'
        $manifestPath = Join-Path $pkg 'package.json'
        if (-not (Test-Path $manifestPath)) {
            $npm = Get-NpmPath
            if ($npm) {
                try {
                    $globalRoot = (& $npm root -g 2>$null | Select-Object -First 1).Trim()
                    $pkg = Join-Path $globalRoot 'supergateway'
                    $manifestPath = Join-Path $pkg 'package.json'
                } catch {}
            }
        }
        if (Test-Path $manifestPath) {
            $manifest = Get-Content $manifestPath -Raw | ConvertFrom-Json
            $bin = if ($manifest.bin -is [string]) { $manifest.bin } else { $manifest.bin.supergateway }
            $p = Join-Path $pkg $bin
            if (Test-Path $p) { return $p }
        }
    }
    return $null
}
function Get-NpmPath {
    $node = Find-Tool 'node'
    if (-not $node) { return $null }
    $candidate = Join-Path (Split-Path $node -Parent) 'npm.cmd'
    if (Test-Path $candidate) { return $candidate }
    $cmd = Get-Command npm.cmd -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return $null
}
function DoubleQuote([string]$text) { return '"' + $text.Replace('"','\"') + '"' }
function Start-Managed([string]$file, [string[]]$arguments, [string]$label) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $file
    $info.Arguments = ($arguments | ForEach-Object { DoubleQuote $_ }) -join ' '
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $node = Find-Tool 'node'
    if ($node) { $info.EnvironmentVariables['PATH'] = (Split-Path $node -Parent) + ';' + $env:PATH }
    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $info
    $script:logCapture.Attach($proc, $label)
    if (-not $proc.Start()) { throw "Cannot start $label" }
    $proc.BeginOutputReadLine()
    $proc.BeginErrorReadLine()
    Add-Log "$label started. PID=$($proc.Id)"
    return $proc
}
function Stop-Managed($proc,[string]$name) {
    if ($proc -and -not $proc.HasExited) {
        try { & taskkill.exe /PID $proc.Id /T /F 2>$null | Out-Null } catch {}
        try { if (-not $proc.HasExited) { $proc.Kill() } } catch {}
        Add-Log "$name stopped"
    }
}
function Read-PublicUrl {
    if (-not $script:tunnel -or $script:tunnel.HasExited) { $script:publicUrl = ''; return }
    try {
        $json = Invoke-RestMethod -Uri 'http://127.0.0.1:4040/api/tunnels' -TimeoutSec 1
        $port = [string]$script:cfg.gatewayPort
        $match = $json.tunnels | Where-Object { $_.public_url -like 'https://*' -and $_.config.addr -like "*:$port*" } | Select-Object -First 1
        if ($match) { $script:publicUrl = [string]$match.public_url }
    } catch {}
}
function Msg([string]$text,[string]$title='MCP Tunnel Manager') {
    [System.Windows.Forms.MessageBox]::Show($text,$title,'OK','Information') | Out-Null
}
function Color([int]$r,[int]$g,[int]$b) { return [System.Drawing.Color]::FromArgb($r,$g,$b) }
# Use Be Vietnam Pro for native WinForms if installed in Windows. No font binaries are bundled.
$installedFamilies = New-Object System.Drawing.Text.InstalledFontCollection
$script:uiFontFamily = if (@($installedFamilies.Families | ForEach-Object { $_.Name }) -contains 'Be Vietnam Pro') { 'Be Vietnam Pro' } else { 'Segoe UI' }
$script:bg = Color 18 23 33; $script:panel = Color 26 34 46; $script:control = Color 37 48 62
$script:accent = Color 158 234 189; $script:fg = Color 230 238 247; $script:muted = Color 163 178 195
function Label([System.Windows.Forms.Control]$parent,[string]$text,[int]$x,[int]$y,[int]$w,[int]$h,[int]$size=10) {
    $l = New-Object System.Windows.Forms.Label
    $l.Text=$text; $l.Location=New-Object System.Drawing.Point($x,$y); $l.Size=New-Object System.Drawing.Size($w,$h)
    $l.ForeColor=$script:fg; $l.Font=New-Object System.Drawing.Font($script:uiFontFamily,$size)
    $parent.Controls.Add($l); return $l
}
function Button([System.Windows.Forms.Control]$parent,[string]$text,[int]$x,[int]$y,[int]$w,[int]$h) {
    $b=New-Object System.Windows.Forms.Button
    $b.Text=$text; $b.Location=New-Object System.Drawing.Point($x,$y); $b.Size=New-Object System.Drawing.Size($w,$h)
    $b.FlatStyle='Flat'; $b.FlatAppearance.BorderColor=$script:control
    $b.BackColor=$script:control; $b.ForeColor=$script:fg; $b.Font=New-Object System.Drawing.Font($script:uiFontFamily,9,[System.Drawing.FontStyle]::Bold)
    $parent.Controls.Add($b); return $b
}
function Input([System.Windows.Forms.Control]$parent,[string]$text,[int]$x,[int]$y,[int]$w,[int]$h) {
    $t=New-Object System.Windows.Forms.TextBox
    $t.Text=$text; $t.Location=New-Object System.Drawing.Point($x,$y); $t.Size=New-Object System.Drawing.Size($w,$h)
    $t.BackColor=Color 13 19 29; $t.ForeColor=$script:fg; $t.BorderStyle='FixedSingle'; $t.Font=New-Object System.Drawing.Font('Consolas',10)
    $parent.Controls.Add($t); return $t
}
$form = New-Object System.Windows.Forms.Form
$form.Text='MCP Tunnel Manager - QuickStart Desktop'
$form.ClientSize=New-Object System.Drawing.Size(1060,740)
$form.MinimumSize=New-Object System.Drawing.Size(1060,740)
$form.BackColor=$script:bg; $form.ForeColor=$script:fg; $form.StartPosition='CenterScreen'
$form.Font=New-Object System.Drawing.Font($script:uiFontFamily,10)
$head=Label $form 'MCP TUNNEL MANAGER' 24 17 460 40 20
$head.Font=New-Object System.Drawing.Font($script:uiFontFamily,20,[System.Drawing.FontStyle]::Bold)
$subtitle=Label $form 'QUICKSTART  |  Multi-MCP + Supergateway + ngrok  |  Windows native' 27 62 850 27 9
$subtitle.ForeColor=$script:muted
$tabs=New-Object System.Windows.Forms.TabControl
$tabs.Location=New-Object System.Drawing.Point(20,100)
$tabs.Size=New-Object System.Drawing.Size(1020,620)
$tabs.BackColor=$script:panel; $tabs.ForeColor=$script:fg
$form.Controls.Add($tabs)
foreach($title in @('Dashboard','MCP Servers','Environment','Logs')) {
    $page=New-Object System.Windows.Forms.TabPage
    $page.Text=$title; $page.BackColor=$script:panel; $page.ForeColor=$script:fg
    $tabs.TabPages.Add($page)
}
$dashboard=$tabs.TabPages[0]; $servers=$tabs.TabPages[1]; $environment=$tabs.TabPages[2]; $logPage=$tabs.TabPages[3]

$dashTitle=Label $dashboard 'Gateway & Public Tunnel' 22 19 600 34 17
$dashTitle.Font=New-Object System.Drawing.Font($script:uiFontFamily,17,[System.Drawing.FontStyle]::Bold)
$script:stateLabel=Label $dashboard 'Checking environment...' 24 67 920 32 11
$script:startGw=Button $dashboard 'START GATEWAY' 24 111 175 43
$script:stopGw=Button $dashboard 'STOP GATEWAY' 207 111 175 43
$script:startNg=Button $dashboard 'START NGROK' 397 111 175 43
$script:stopNg=Button $dashboard 'STOP NGROK' 579 111 175 43
$script:consent=New-Object System.Windows.Forms.CheckBox
$script:consent.Text='I understand: public MCP endpoints can expose local tool permissions.'
$script:consent.Location=New-Object System.Drawing.Point(25,168); $script:consent.Size=New-Object System.Drawing.Size(850,28)
$script:consent.ForeColor=Color 250 204 148
$dashboard.Controls.Add($script:consent)
$warning=Label $dashboard 'Use only trusted MCPs. This quickstart does not implement ChatGPT OAuth authentication.' 24 201 920 25 9
$warning.ForeColor=Color 247 185 127
$baseTitle=Label $dashboard 'PUBLIC BASE URL' 25 252 350 24 9
$script:publicInput=Input $dashboard '(not connected)' 25 281 780 32
$script:publicInput.ReadOnly=$true
$copyBase=Button $dashboard 'COPY' 815 279 100 36
$refreshBase=Button $dashboard 'REFRESH' 25 330 110 35
$endTitle=Label $dashboard 'MCP ENDPOINTS' 25 387 400 25 12
$script:endpointsBox=New-Object System.Windows.Forms.TextBox
$script:endpointsBox.Multiline=$true; $script:endpointsBox.ReadOnly=$true
$script:endpointsBox.ScrollBars='Vertical'; $script:endpointsBox.Font=New-Object System.Drawing.Font('Consolas',10)
$script:endpointsBox.Location=New-Object System.Drawing.Point(25,419); $script:endpointsBox.Size=New-Object System.Drawing.Size(890,140)
$script:endpointsBox.BackColor=Color 13 19 29; $script:endpointsBox.ForeColor=$script:accent
$dashboard.Controls.Add($script:endpointsBox)

Label $servers 'Configured MCP Servers' 22 17 500 34 16 | Out-Null
$script:list=New-Object System.Windows.Forms.DataGridView
$script:list.Location=New-Object System.Drawing.Point(22,62); $script:list.Size=New-Object System.Drawing.Size(944,192)
$script:list.AllowUserToAddRows=$false; $script:list.AllowUserToDeleteRows=$false; $script:list.ReadOnly=$true
$script:list.MultiSelect=$false; $script:list.SelectionMode='FullRowSelect'; $script:list.AutoSizeColumnsMode='Fill'
$script:list.BackgroundColor=Color 14 21 31; $script:list.DefaultCellStyle.BackColor=Color 23 32 43
$script:list.DefaultCellStyle.ForeColor=$script:fg; $script:list.DefaultCellStyle.SelectionBackColor=Color 37 85 62
$script:list.ColumnHeadersDefaultCellStyle.BackColor=$script:control
foreach($col in @('Enabled','Name','Slug','Type','Command / URL')) { [void]$script:list.Columns.Add($col,$col) }
$script:list.Columns[0].FillWeight=43; $script:list.Columns[1].FillWeight=120; $script:list.Columns[2].FillWeight=90
$script:list.Columns[3].FillWeight=55; $script:list.Columns[4].FillWeight=220
$servers.Controls.Add($script:list)
Label $servers 'Display Name' 23 274 140 22 9 | Out-Null
$script:mName=Input $servers '' 23 300 226 29
Label $servers 'URL Slug' 260 274 140 22 9 | Out-Null
$script:mSlug=Input $servers '' 260 300 213 29
Label $servers 'Source Type' 482 274 140 22 9 | Out-Null
$script:mKind=New-Object System.Windows.Forms.ComboBox
$script:mKind.Location=New-Object System.Drawing.Point(482,300); $script:mKind.Size=New-Object System.Drawing.Size(150,29)
$script:mKind.DropDownStyle='DropDownList'; $script:mKind.Items.AddRange(@('stdio','http','sse')); $script:mKind.SelectedIndex=0
$servers.Controls.Add($script:mKind)
$script:mEnabled=New-Object System.Windows.Forms.CheckBox
$script:mEnabled.Text='Enabled'; $script:mEnabled.Checked=$true
$script:mEnabled.Location=New-Object System.Drawing.Point(654,301); $script:mEnabled.Size=New-Object System.Drawing.Size(145,28)
$servers.Controls.Add($script:mEnabled)
Label $servers 'Command (STDIO) OR Upstream URL (HTTP/SSE)' 23 347 650 23 9 | Out-Null
$script:mCommand=Input $servers '' 23 374 940 30
Label $servers 'STDIO arguments - one argument per line' 23 420 650 24 9 | Out-Null
$script:mArgs=Input $servers '' 23 450 940 65
$script:mArgs.Multiline=$true; $script:mArgs.ScrollBars='Vertical'
$script:new=Button $servers 'NEW' 23 528 120 42
$script:save=Button $servers 'SAVE / UPDATE' 152 528 172 42
$script:remove=Button $servers 'DELETE' 332 528 124 42
$script:editId=''

Label $environment 'Portable installation directory' 22 17 700 30 16 | Out-Null
$script:folder=Input $environment $script:cfg.installDir 22 65 718 32
$choose=Button $environment 'BROWSE' 749 64 102 34
$saveFolder=Button $environment 'SAVE' 860 64 98 34
Label $environment 'Gateway port' 23 120 150 24 10 | Out-Null
$script:portField=Input $environment ([string]$script:cfg.gatewayPort) 23 150 135 31
$script:depLabel=Label $environment 'Click CHECK to detect installed tools' 23 200 900 28 10
$check=Button $environment 'CHECK TOOLS' 23 238 168 40
$installNode=Button $environment '1. INSTALL NODE.JS LTS' 23 300 272 43
$installSg=Button $environment '2. INSTALL SUPERGATEWAY' 305 300 290 43
$installNg=Button $environment '3. INSTALL NGROK' 606 300 236 43
Label $environment 'ngrok Authtoken (from dashboard.ngrok.com)' 23 407 590 23 10 | Out-Null
$script:tokenField=Input $environment '' 23 436 708 32
$script:tokenField.UseSystemPasswordChar=$true
$saveToken=Button $environment 'SAVE TOKEN' 745 435 153 37
$installAll=Button $environment 'INSTALL ALL MISSING TOOLS' 23 356 330 40
$installNote=Label $environment 'CLI installers open in PowerShell. Finish installation, then click CHECK TOOLS.' 23 503 915 55 10
$installNote.ForeColor=$script:muted

$script:logBox=New-Object System.Windows.Forms.TextBox
$script:logBox.Multiline=$true; $script:logBox.ReadOnly=$true; $script:logBox.ScrollBars='Both'
$script:logBox.WordWrap=$false; $script:logBox.Location=New-Object System.Drawing.Point(17,19)
$script:logBox.Size=New-Object System.Drawing.Size(969,520)
$script:logBox.BackColor=Color 11 17 25; $script:logBox.ForeColor=Color 177 237 196
$script:logBox.Font=New-Object System.Drawing.Font('Consolas',9)
$logPage.Controls.Add($script:logBox)
$clearLog=Button $logPage 'CLEAR LOG' 17 548 122 36
$copyLog=Button $logPage 'COPY LOG' 148 548 122 36

function Update-UI {
    $gwAlive = $script:gateway -and -not $script:gateway.HasExited
    $ngAlive = $script:tunnel -and -not $script:tunnel.HasExited
    $script:startGw.Enabled = -not $gwAlive
    $script:stopGw.Enabled = [bool]$gwAlive
    $script:startNg.Enabled = [bool]($gwAlive -and -not $ngAlive -and $script:consent.Checked)
    $script:stopNg.Enabled = [bool]$ngAlive
    $script:stateLabel.Text = "Gateway: $(if($gwAlive){'ONLINE'}else{'OFFLINE'})   |   ngrok: $(if($ngAlive){'ONLINE'}else{'OFFLINE'})   |   Port: $($script:cfg.gatewayPort)"
    $script:publicInput.Text = $(if ($script:publicUrl) { $script:publicUrl } else { '(not connected)' })
    $lines = @()
    foreach($p in $script:cfg.profiles) {
        if (-not $p.enabled) { continue }
        $prefix = if ($script:publicUrl) { $script:publicUrl } else { "http://127.0.0.1:$($script:cfg.gatewayPort)" }
        $lines += "$($p.name): $prefix/$($p.slug)/mcp"
    }
    $script:endpointsBox.Text = $lines -join [Environment]::NewLine
}
function Refresh-List {
    $script:list.Rows.Clear()
    foreach($p in $script:cfg.profiles) {
        $detail = if ($p.kind -eq 'stdio') { "$($p.command) $($p.args -join ' ')" } else { $p.url }
        [void]$script:list.Rows.Add($(if($p.enabled){'YES'}else{'NO'}), $p.name, $p.slug, $p.kind, $detail)
    }
    Update-UI
}
function Check-Tools {
    $node=Find-Tool 'node'; $npm=Get-NpmPath; $sg=Find-Tool 'supergateway'; $ng=Find-Tool 'ngrok'
    $script:depLabel.Text="Node: $(if($node){'OK'}else{'MISSING'})   |   npm: $(if($npm){'OK'}else{'MISSING'})   |   Supergateway: $(if($sg){'OK'}else{'MISSING'})   |   ngrok: $(if($ng){'OK'}else{'MISSING'})"
    Add-Log $script:depLabel.Text
}
$script:list.add_SelectionChanged({
    if ($script:list.SelectedRows.Count -eq 0) { return }
    $row = $script:list.SelectedRows[0].Index
    $p = @($script:cfg.profiles)[$row]
    if (-not $p) { return }
    $script:editId = $p.id; $script:mName.Text=$p.name; $script:mSlug.Text=$p.slug
    $script:mKind.SelectedItem=$p.kind; $script:mEnabled.Checked=[bool]$p.enabled
    $script:mCommand.Text=$(if($p.kind -eq 'stdio'){$p.command}else{$p.url})
    $script:mArgs.Text=($p.args -join [Environment]::NewLine)
})
$script:new.Add_Click({ $script:list.ClearSelection(); $script:editId=''; $script:mName.Text=''; $script:mSlug.Text=''; $script:mKind.SelectedItem='stdio'; $script:mCommand.Text=''; $script:mArgs.Text=''; $script:mEnabled.Checked=$true })
$script:save.Add_Click({
    try {
        if ($script:gateway -and -not $script:gateway.HasExited) { throw 'Stop the gateway before editing profiles.' }
        $slug=$script:mSlug.Text.Trim().ToLowerInvariant()
        if ($slug -cnotmatch '^[a-z0-9_-]+$') { throw 'Slug must contain a-z, 0-9, - or _.' }
        if (-not $script:mName.Text.Trim()) { throw 'Enter display name.' }
        $kind=[string]$script:mKind.SelectedItem
        if (-not $script:mCommand.Text.Trim()) { throw 'Enter command or upstream URL.' }
        if ($kind -ne 'stdio' -and $script:mCommand.Text -notmatch '^https?://') { throw 'URL must start with http:// or https://.' }
        foreach($p in $script:cfg.profiles) { if ($p.slug -eq $slug -and $p.id -ne $script:editId) { throw 'Slug already exists.' } }
        $arguments = @($script:mArgs.Lines | ForEach-Object { $_.Trim() } | Where-Object { $_ })
        $p=[pscustomobject]@{
            id=$(if($script:editId){$script:editId}else{[guid]::NewGuid().ToString()});
            name=$script:mName.Text.Trim(); slug=$slug; kind=$kind;
            command=$(if($kind -eq 'stdio'){$script:mCommand.Text.Trim()}else{''});
            args=$arguments;
            url=$(if($kind -eq 'stdio'){''}else{$script:mCommand.Text.Trim()}); enabled=[bool]$script:mEnabled.Checked
        }
        $list = New-Object 'System.Collections.Generic.List[object]'
        foreach($other in $script:cfg.profiles) { if ($other.id -ne $p.id) { $list.Add($other) } }
        $list.Add($p); $script:cfg.profiles=@($list.ToArray()); Save-Config; Refresh-List
        Add-Log "Saved MCP: $($p.name) ($slug)"; $script:editId=''
    } catch { Msg $_.Exception.Message 'Invalid MCP Configuration' }
})
$script:remove.Add_Click({
    if (-not $script:editId) { return }
    if ($script:gateway -and -not $script:gateway.HasExited) { Msg 'Stop gateway before deleting.'; return }
    $script:cfg.profiles=@($script:cfg.profiles | Where-Object { $_.id -ne $script:editId }); $script:editId=''
    Save-Config; Refresh-List; Add-Log 'Deleted profile'
})
$choose.Add_Click({
    $picker=New-Object System.Windows.Forms.FolderBrowserDialog
    $picker.Description='Choose portable tools installation directory'
    if (Test-Path $script:folder.Text) { $picker.SelectedPath=$script:folder.Text }
    if ($picker.ShowDialog() -eq 'OK') { $script:folder.Text=$picker.SelectedPath }
})
$saveFolder.Add_Click({
    try {
        if ($script:gateway -and -not $script:gateway.HasExited) { throw 'Stop gateway first.' }
        $p=$script:folder.Text.Trim(); if (-not [System.IO.Path]::IsPathRooted($p)) { throw 'Choose absolute path.' }
        $number=0; if (-not [int]::TryParse($script:portField.Text,[ref]$number) -or $number -lt 1024 -or $number -gt 65535) { throw 'Port must be between 1024 and 65535.' }
        New-Item -ItemType Directory -Force -Path $p | Out-Null
        $script:cfg.installDir=$p; $script:cfg.gatewayPort=$number; Save-Config
        Check-Tools; Update-UI; Msg 'Settings saved.'
    } catch { Msg $_.Exception.Message 'Settings Error' }
})
$check.Add_Click({ Check-Tools })
function Run-Installer([string]$kind) {
    try {
        if ($script:installProcess -and -not $script:installProcess.HasExited) { throw 'An installation is already running.' }
        if ($kind -eq 'supergateway' -and -not (Find-Tool 'node')) { throw 'Please install Node.js first.' }
        $scriptPath=Join-Path $script:rootProject 'src-tauri\scripts\install-tools.ps1'
        $arguments="-NoProfile -ExecutionPolicy Bypass -File $(DoubleQuote $scriptPath) -Kind $kind -InstallRoot $(DoubleQuote $script:cfg.installDir)"
        Add-Log "Starting $kind installer via PowerShell CLI..."
        $script:installProcess=Start-Process -FilePath 'powershell.exe' -ArgumentList $arguments -PassThru
    } catch { Msg $_.Exception.Message 'Installer Error' }
}
$installNode.Add_Click({ Run-Installer 'node' })
$installSg.Add_Click({ Run-Installer 'supergateway' })
$installNg.Add_Click({ Run-Installer 'ngrok' })
$installAll.Add_Click({
    try {
        if ($script:installProcess -and -not $script:installProcess.HasExited) { throw 'Installation already running.' }
        $scriptPath=Join-Path $script:rootProject 'windows-quickstart\install-all.ps1'
        $args="-NoProfile -ExecutionPolicy Bypass -File $(DoubleQuote $scriptPath) -InstallRoot $(DoubleQuote $script:cfg.installDir)"
        Add-Log 'Installing all missing tools via CLI...'
        $script:installProcess=Start-Process -FilePath 'powershell.exe' -ArgumentList $args -PassThru
    } catch { Msg $_.Exception.Message 'Installer Error' }
})
$saveToken.Add_Click({
    try {
        $exe=Find-Tool 'ngrok'; if (-not $exe) { throw 'Install ngrok first.' }
        if (-not $script:tokenField.Text.Trim()) { throw 'Enter authtoken.' }
        $output=& $exe config add-authtoken $script:tokenField.Text.Trim() 2>&1
        if ($LASTEXITCODE -ne 0) { throw ($output -join ' ') }
        $script:tokenField.Text=''; Add-Log 'Saved ngrok authtoken to ngrok config'; Msg 'ngrok Authtoken saved.'
    } catch { Msg $_.Exception.Message 'ngrok Error' }
})
$script:startGw.Add_Click({
    try {
        if ($script:gateway -and -not $script:gateway.HasExited) { return }
        $node=Find-Tool 'node'; $sg=Find-Tool 'supergateway'
        if (-not $node -or -not $sg) { throw 'Install Node.js and Supergateway first (Environment tab).' }
        $enabled=@($script:cfg.profiles | Where-Object { $_.enabled })
        if ($enabled.Count -eq 0) { throw 'Enable at least one MCP Server.' }
        $jsonServers=@{}
        foreach($p in $enabled) {
            if ($p.kind -eq 'stdio') { $jsonServers[$p.slug]=@{command=$p.command;args=@($p.args);outputTransport='streamableHttp'} }
            else { $jsonServers[$p.slug]=@{url=$p.url;type=$p.kind;outputTransport='streamableHttp'} }
        }
        $file=Join-Path $script:appHome 'runtime-gateway.json'
        $serverJson = @{port=[int]$script:cfg.gatewayPort;host='127.0.0.1';outputTransport='streamableHttp';mcpServers=$jsonServers} | ConvertTo-Json -Depth 30
        [System.IO.File]::WriteAllText($file, $serverJson, (New-Object System.Text.UTF8Encoding($false)))
        # Port availability checked before launch.
        $checkSocket=New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback,[int]$script:cfg.gatewayPort)
        $checkSocket.Start(); $checkSocket.Stop()
        $script:gateway=Start-Managed $node @($sg,'--config',$file) 'Gateway'
        Update-UI
    } catch { Add-Log "Gateway failed: $($_.Exception.Message)"; Msg $_.Exception.Message 'Gateway Error' }
})
$script:stopGw.Add_Click({ Stop-Managed $script:tunnel 'ngrok'; Stop-Managed $script:gateway 'Gateway'; $script:publicUrl=''; Update-UI })
$script:startNg.Add_Click({
    try {
        if (-not $script:consent.Checked) { throw 'Please check the public endpoint security confirmation.' }
        if (-not $script:gateway -or $script:gateway.HasExited) { throw 'Start gateway first.' }
        $ngrok=Find-Tool 'ngrok'; if (-not $ngrok) { throw 'Install ngrok first.' }
        $local="http://127.0.0.1:$($script:cfg.gatewayPort)"
        $script:tunnel=Start-Managed $ngrok @('http',$local,'--log','stdout') 'ngrok'
        Update-UI
    } catch { Add-Log "ngrok failed: $($_.Exception.Message)"; Msg $_.Exception.Message 'ngrok Error' }
})
$script:stopNg.Add_Click({ Stop-Managed $script:tunnel 'ngrok'; $script:publicUrl=''; Update-UI })
$copyBase.Add_Click({ if ($script:publicUrl) { [System.Windows.Forms.Clipboard]::SetText($script:publicUrl); Add-Log 'Copied public base URL' } })
$refreshBase.Add_Click({ Read-PublicUrl; Update-UI })
$clearLog.Add_Click({ $script:logBox.Clear(); $script:messages.Clear() })
$copyLog.Add_Click({ [System.Windows.Forms.Clipboard]::SetText($script:logBox.Text) })
$timer=New-Object System.Windows.Forms.Timer
$timer.Interval=2000
$timer.Add_Tick({
    $line=''
    while ($script:logCapture.Queue.TryDequeue([ref]$line)) { Add-Log $line; $line='' }
    Read-PublicUrl; Update-UI
    if ($script:installProcess -and $script:installProcess.HasExited) {
        Add-Log "Installer process finished (exit code: $($script:installProcess.ExitCode))."
        $script:installProcess=$null; Check-Tools
    }
})
$form.Add_Shown({ Refresh-List; Check-Tools; $timer.Start(); Add-Log 'QuickStart Desktop ready.' })
$form.Add_FormClosing({ $timer.Stop(); Stop-Managed $script:tunnel 'ngrok'; Stop-Managed $script:gateway 'Gateway' })
[void]$form.ShowDialog()
