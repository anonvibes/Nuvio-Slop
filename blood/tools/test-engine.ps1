# Every engine test, in four groups at the same time. Needs BLOOD_CC (clang) and the path of blood.exe.
#   powershell -File tools/test-engine.ps1 <blood.exe> [log folder]
# The sound and subtitle matching tests are heavy sums, so they run optimised.
param([Parameter(Mandatory)][string]$Blood, [string]$Logs = "$env:TEMP\blood-engine-tests")
$root = Split-Path $PSScriptRoot
$engine = Join-Path $root 'engine'
New-Item -ItemType Directory -Force $Logs | Out-Null
$heavy = 'audiosync', 'subsync_auto', 'subsync_load'
$first = 'account', 'bridge', 'content', 'core', 'debrid', 'home', 'library', 'metadata', 'native', 'player_runtime'
# Whatever is not named above, so a new area is never left out.
$holds = { param($d) @(Get-ChildItem $d -Recurse -Filter '*_tests.blood').Count -gt 0 }
$rest = @(Get-ChildItem $engine -Directory | Where-Object { ($heavy + $first) -notcontains $_.Name -and (& $holds $_.FullName) } | ForEach-Object Name) +
    @(Get-ChildItem $engine -File -Filter '*_tests.blood' | ForEach-Object Name)
# Every other name goes to the second half: together they take longest.
$half = @(0, 1 | ForEach-Object { $side = $_; ,@(for ($i = $side; $i -lt $rest.Count; $i += 2) { $rest[$i] }) })
$groups = [ordered]@{
    sums = @($heavy, '--release'); first = @($first, '--dev'); rest1 = @($half[0], '--dev'); rest2 = @($half[1], '--dev')
}
$env:BLOOD_JOBS = [Math]::Max(2, [int]([Environment]::ProcessorCount / 3))
$start = Get-Date
$running = foreach ($name in $groups.Keys) {
    $targets = ($groups[$name][0] | ForEach-Object { "engine/$_" }) -join ' '
    $info = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"`"$Blood`" test $targets $($groups[$name][1]) > `"$Logs\$name.log`" 2>&1`""
    $info.WorkingDirectory = $root; $info.UseShellExecute = $false; $info.CreateNoWindow = $true
    [pscustomobject]@{ Name = $name; Process = [Diagnostics.Process]::Start($info) }
}
$failed = 0; $total = 0
foreach ($r in $running) {
    $r.Process.WaitForExit()
    $log = Get-Content "$Logs\$($r.Name).log"
    $sum = $log | Where-Object { $_ -match 'picked=(\d+)' } | Select-Object -Last 1
    if ($sum -match 'executed=(\d+)') { $total += [int]$Matches[1] }
    "$($r.Name): exit $($r.Process.ExitCode), $([int]($r.Process.ExitTime - $start).TotalSeconds) s, $sum"
    if ($r.Process.ExitCode -ne 0) { $failed = 1; $log | Select-Object -Last 30 }
}
"$total tests in $([int]((Get-Date) - $start).TotalSeconds) s"
exit $failed
