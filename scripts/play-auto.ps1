# Starts the title with the profile this PC can actually hold.
# A 12 GB RTX gets Series S and the mips the frame samples. The ray-tracing
# builder stays off: its compacted-size race resets the machine. A 16 GB card
# keeps Series X. Pass-through of the exe path.
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateSet('diag', 'release')][string]$Build = 'release'
)
& "$PSScriptRoot\play-foxhound.ps1" -Exe $Exe -Build $Build -Auto
