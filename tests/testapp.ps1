# A small native app the agent can safely drive. Every interaction is logged
# with a timestamp, which is the ground truth for the end-to-end test.
param([string]$Log = "$PSScriptRoot\logs\app.jsonl")

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force (Split-Path $Log) | Out-Null

function Write-Event([string]$name, [string]$value = "") {
    $t = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $line = @{ t = $t; name = $name; value = $value } | ConvertTo-Json -Compress
    [IO.File]::AppendAllText($Log, $line + "`n")
    $status.Text = "Last: $name $value"
}

$form = New-Object Windows.Forms.Form
$form.Text = "Agent Test App"
$form.ClientSize = New-Object Drawing.Size(720, 460)
$form.StartPosition = "CenterScreen"
$form.TopMost = $true
$form.Font = New-Object Drawing.Font("Segoe UI", 10)

function Add-Control($type, $text, $x, $y, $w, $h) {
    $c = New-Object "Windows.Forms.$type"
    $c.Text = $text
    $c.SetBounds($x, $y, $w, $h)
    $form.Controls.Add($c)
    $c
}

$i = 0
foreach ($name in "New", "Open", "Save", "Save As", "Undo") {
    $b = Add-Control Button $name (20 + $i * 120) 20 110 36
    $b.Add_Click({ param($s) Write-Event "click" $s.Text })
    $i++
}
$i = 0
foreach ($name in "Compose", "Reply", "Archive", "Delete", "Settings") {
    $b = Add-Control Button $name (20 + $i * 120) 70 110 36
    $b.Add_Click({ param($s) Write-Event "click" $s.Text })
    $i++
}

$y = 130
foreach ($name in "Search", "Subject", "Message") {
    Add-Control Label $name 20 ($y + 3) 80 24 | Out-Null
    $t = Add-Control TextBox "" 110 $y 480 28
    $t.AccessibleName = $name
    $t.Tag = $name
    $t.Add_TextChanged({ param($s) Write-Event "text:$($s.Tag)" $s.Text })
    $y += 44
}
foreach ($name in "Dark mode", "Notifications") {
    $c = Add-Control CheckBox $name 110 $y 200 28
    $c.Add_CheckedChanged({ param($s) Write-Event "check:$($s.Text)" "$($s.Checked)" })
    $y += 34
}

# A button that keeps moving, to exercise the stale-target check.
$moving = Add-Control Button "Moving target" 420 270 140 36
$moving.Add_Click({ Write-Event "click" "Moving target" })
$timer = New-Object Windows.Forms.Timer
$timer.Interval = 1500
$timer.Add_Tick({ $moving.Left = if ($moving.Left -eq 420) { 560 } else { 420 } })
$timer.Start()

$status = Add-Control Label "Ready" 20 420 680 28
$form.Add_Shown({ $form.Activate() })
[void]$form.ShowDialog()
