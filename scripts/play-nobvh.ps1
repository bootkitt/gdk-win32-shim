# Normal foxhound launch with BVH forced off (no timed A/B killer).
param([Parameter(Mandatory)][string]$Exe)
& "$PSScriptRoot\play-foxhound.ps1" -Exe $Exe -Build release -More @{ VICTORY_BVH_BUILDER = '0' }
