# Timed A/B runs: foxhound defaults, BVH always off, one diagnostic switch per run.
# Writes a summary to .temp\ab-measure-*.md from %LOCALAPPDATA%\victory\logs.
#
#   .\scripts\ab-measure.ps1
#   .\scripts\ab-measure.ps1 -Seconds 180 -Only baseline,send_changed
param(
    [string]$Exe = '',
    [int]$Seconds = 180,
    [string]$Only = 'baseline,send_changed,barrier_test,wc_back_on',
    [ValidateSet('diag', 'release')][string]$Build = 'release'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$temp = Join-Path $repo '.temp'
New-Item -ItemType Directory -Force -Path $temp | Out-Null
$play = Join-Path $repo 'scripts\play-foxhound.ps1'
$logsDir = Join-Path $env:LOCALAPPDATA 'victory\logs'

if (-not $Exe) {
    $desk = Join-Path $env:USERPROFILE 'Desktop\GTAVI\game_scarlett_master.exe'
    if (Test-Path -LiteralPath $desk) { $Exe = $desk }
}
if (-not $Exe -or -not (Test-Path -LiteralPath $Exe)) {
    throw 'Pass -Exe path\to\game_scarlett_master.exe'
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$report = Join-Path $temp "ab-measure-$stamp.md"

# Each variant is foxhound + these -More overrides. BVH never on.
$all = [ordered]@{
    baseline      = @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info' }
    send_changed  = @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info'; VICTORY_SEND_CHANGED = '1' }
    barrier_test  = @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info'; VICTORY_BARRIER_TEST = 'groups' }
    xmem_types    = @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info'; VICTORY_D3D_XMEM_TYPES = '1' }
    wc_back_on    = @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info'; VICTORY_WC_NO_BACK = '0' }
    land_skip_off = @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info'; VICTORY_LAND_SKIP = '0' }
    wide_merge_off= @{ VICTORY_BVH_BUILDER = '0'; VICTORY_LOG = 'info'; VICTORY_WIDE_MERGE = '0' }
}

$pick = $Only.Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ -and $all.Contains($_) }
"# A/B measure $stamp`n`n- Exe: ``$Exe```n- Seconds/run: $Seconds`n- Build: $Build`n- BVH: **off**`n- Variants: $($pick -join ', ')`n" |
    Set-Content -LiteralPath $report -Encoding utf8

function Stop-Game {
    Get-Process victory, game_scarlett_master -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 3
}

function Add-Summary([string]$name, [string]$logPath) {
    $block = New-Object System.Text.StringBuilder
    [void]$block.AppendLine("## $name")
    [void]$block.AppendLine()
    if (-not (Test-Path -LiteralPath $logPath)) {
        [void]$block.AppendLine('Log missing.')
        [void]$block.AppendLine()
        Add-Content -LiteralPath $report -Value $block.ToString() -Encoding utf8
        return
    }
    $lines = Get-Content -LiteralPath $logPath -Encoding utf8
    [void]$block.AppendLine("- Log: ``$logPath`` ($($lines.Count) lines)")
    [void]$block.AppendLine()
    $patterns = @(
        @{ t = 'FPS'; re = '\bfps,' },
        @{ t = 'Prepare'; re = 'preparing per frame' },
        @{ t = 'Land/copies'; re = 'landing per frame|clean ranges skipped|our passes over copies|held already by an earlier fetch' },
        @{ t = 'Textures'; re = 'textures from the first level|waiting for their memory|passed over' },
        @{ t = 'Diag'; re = 'would_skip_drain|D3D XMem|CreatePipelineLibrary|title_texel_upload|bank.XOR|BVH_BUILDER' }
    )
    foreach ($p in $patterns) {
        [void]$block.AppendLine("### $($p.t)")
        [void]$block.AppendLine('```')
        $hits = $lines | Select-String -Pattern $p.re | Select-Object -Last 5
        if ($hits) { foreach ($h in $hits) { [void]$block.AppendLine($h.Line) } }
        else { [void]$block.AppendLine('(none)') }
        [void]$block.AppendLine('```')
        [void]$block.AppendLine()
    }
    Add-Content -LiteralPath $report -Value $block.ToString() -Encoding utf8
}

foreach ($name in $pick) {
    Write-Host ""
    Write-Host "=== $name ($Seconds s, BVH=0) ===" -ForegroundColor Cyan
    Stop-Game
    $more = $all[$name]
    $job = Start-Job -Name "ab-$name" -ScriptBlock {
        param($Play, $Exe, $Build, $More)
        & $Play -Exe $Exe -Build $Build -NoFrameGenReady -More $More
    } -ArgumentList $play, $Exe, $Build, $more

    $t0 = Get-Date
    while ($job.State -eq 'Running' -and ((Get-Date) - $t0).TotalSeconds -lt $Seconds) {
        Start-Sleep -Seconds 10
        $sec = [int]((Get-Date) - $t0).TotalSeconds
        Write-Host "  ${sec}s / $Seconds  job=$($job.State)"
    }
    if ($job.State -eq 'Running') {
        Write-Host '  timeout — killing game'
        Stop-Game
        Stop-Job $job -Force -ErrorAction SilentlyContinue
    }
    Receive-Job $job -ErrorAction SilentlyContinue | Out-Null
    Remove-Job $job -Force -ErrorAction SilentlyContinue
    Stop-Game
    Start-Sleep -Seconds 2
    $log = Get-ChildItem $logsDir -Filter 'victory-nvidia-*.log' |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    Write-Host "  log: $($log.FullName)"
    Add-Summary $name $log.FullName
}

Write-Host ""
Write-Host "Report: $report"
Write-Host "-----"
Get-Content -LiteralPath $report
