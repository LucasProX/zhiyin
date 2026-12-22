#Requires -Version 7.0
# Read-only comparison of the six Windows default endpoint roles. Callers
# supply the two pairs independently verified against PnP by Inspect-StarY360.
function Assert-LiltStarRoles {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)]$BeforeDevice,
        [Parameter(Mandatory)]$CurrentDevice,
        [Parameter(Mandatory)][string]$BeforeJson,
        [Parameter(Mandatory)][string]$CurrentJson
    )
    Set-StrictMode -Version Latest
    if (-not $BeforeDevice.Parent -or $CurrentDevice.Parent -ne $BeforeDevice.Parent -or
        -not $BeforeDevice.KsInstance -or $CurrentDevice.KsInstance -ne $BeforeDevice.KsInstance) {
        throw 'The physical USB parent or KS interface changed.'
    }
    function ConvertTo-LiltRoleMap([string]$Json) {
        $records = @($Json | ConvertFrom-Json -ErrorAction Stop)
        if ($records.Count -ne 6) { throw 'Expected six Windows default audio roles.' }
        $map = @{}
        foreach ($row in $records) {
            $name = "$($row.flow).$($row.role)"
            if ($row.flow -cnotin @('input','output') -or $row.role -cnotin @('console','media','communications') -or
                $row.id -isnot [string] -or [string]::IsNullOrWhiteSpace($row.id) -or $map.ContainsKey($name)) {
                throw 'Incomplete or duplicate Windows default audio role.'
            }
            $map[$name] = $row.id
        }
        return $map
    }
    $before = ConvertTo-LiltRoleMap $BeforeJson
    $current = ConvertTo-LiltRoleMap $CurrentJson
    foreach ($device in @($BeforeDevice,$CurrentDevice)) {
        if ($device.CaptureId -notlike '{0.0.1.00000000}.{*}' -or $device.RenderId -notlike '{0.0.0.00000000}.{*}') {
            throw 'The verified capture and render endpoints have inconsistent directions.'
        }
    }
    foreach ($role in $before.Keys) {
        $side = if ($role.StartsWith('input.')) { 'CaptureId' } else { 'RenderId' }
        if ($before[$role] -eq $BeforeDevice.$side) {
            if ($current[$role] -eq $CurrentDevice.$side) { continue }
        } elseif ($current[$role] -ceq $before[$role]) { continue }
        throw "Windows default audio role changed: $role."
    }
}
