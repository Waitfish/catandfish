$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$WarningPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
$request = $env:CATANDFISH_IP_CONFIG_REQUEST | ConvertFrom-Json
$adapter = Get-NetAdapter -IncludeHidden | Where-Object { [guid]$_.InterfaceGuid -eq [guid]$request.guid }
if (@($adapter).Count -ne 1) { throw 'The selected Windows network adapter was not found.' }
$index = $adapter.ifIndex

function Read-State {
    $interface = Get-NetIPInterface -InterfaceIndex $index -AddressFamily IPv4 -ErrorAction SilentlyContinue
    if (!$interface) { throw 'IPv4 is not enabled on the selected Windows adapter.' }
    $local = @(Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue)
    $routes = @(Get-NetRoute -InterfaceIndex $index -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | Sort-Object RouteMetric)
    $dns = Get-DnsClientServerAddress -InterfaceIndex $index -AddressFamily IPv4
    $key = 'HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{' + [guid]$adapter.InterfaceGuid + '}'
    $nameServer = Get-ItemPropertyValue -LiteralPath $key -Name NameServer -ErrorAction SilentlyContinue
    [pscustomobject]@{
        name = [string]$adapter.Name
        mac = [string]$adapter.MacAddress
        dhcp = $interface.Dhcp -eq 'Enabled'
        addresses = @($local | Where-Object InterfaceIndex -eq $index | ForEach-Object {
            @{ ip = $_.IPAddress; prefix = [int]$_.PrefixLength; dhcp = $_.PrefixOrigin -eq 'Dhcp'; preferred = $_.AddressState -eq 'Preferred' }
        })
        other_addresses = @($local | Where-Object InterfaceIndex -ne $index | ForEach-Object IPAddress)
        gateways = @($routes | ForEach-Object NextHop)
        dns = @($dns.ServerAddresses | Where-Object { $_ })
        dns_static = ![string]::IsNullOrWhiteSpace($nameServer)
    }
}

$before = Read-State
if ($request.action -eq 'read') {
    $lease = $before.addresses | Where-Object { $_.dhcp -and $_.preferred -and $_.ip -notlike '169.254.*' }
    if ($request.renew -and $before.dhcp -and !$lease -and $adapter.Status -eq 'Up') {
        try {
            $config = Get-CimInstance Win32_NetworkAdapterConfiguration -Filter "InterfaceIndex = $index"
            if ($config) { Invoke-CimMethod -InputObject $config -MethodName RenewDHCPLease -OperationTimeoutSec 8 | Out-Null }
        } catch {
            # An absent or unreachable DHCP server must still allow static addressing.
        }
        $before = Read-State
    }
    $before | ConvertTo-Json -Depth 6 -Compress
    exit
}
if ($request.action -ne 'apply') { throw 'Unknown IP configuration operation.' }
if ($before.dhcp -ne $request.expected_dhcp) { throw 'The adapter configuration changed. Reopen the drawer and review the new settings.' }

$addresses = @($request.addresses | Where-Object { $_ })
foreach ($address in $addresses) {
    if ($before.other_addresses -contains $address.ip) { throw "IPv4 address already assigned to another adapter: $($address.ip)" }
}
$originalRoutes = @(Get-NetRoute -InterfaceIndex $index -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue)
$created = [System.Collections.Generic.List[string]]::new()
$changed = [System.Collections.Generic.List[object]]::new()
$changedDhcp = $false
$changedRoutes = $false
$changedDns = $false

function Current-Address([string]$ip) {
    Get-NetIPAddress -InterfaceIndex $index -AddressFamily IPv4 -IPAddress $ip -ErrorAction SilentlyContinue
}
function Default-Routes {
    Get-NetRoute -InterfaceIndex $index -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue
}
function Write-Dns($servers) {
    if (@($servers | Where-Object { $_ }).Count) {
        Get-DnsClientServerAddress -InterfaceIndex $index -AddressFamily IPv4 | Set-DnsClientServerAddress -ServerAddresses ([string[]]$servers)
    } else {
        Get-DnsClientServerAddress -InterfaceIndex $index -AddressFamily IPv4 | Set-DnsClientServerAddress -ResetServerAddresses
    }
}

try {
    if ($addresses.Count) {
        if ($before.dhcp) {
            $changedDhcp = $true
            Set-NetIPInterface -InterfaceIndex $index -AddressFamily IPv4 -Dhcp Disabled | Out-Null
            foreach ($old in $before.addresses | Where-Object dhcp) {
                Current-Address $old.ip | Remove-NetIPAddress -Confirm:$false
            }
        }
        foreach ($address in $addresses) {
            $old = Current-Address $address.ip
            if (!$old) {
                New-NetIPAddress -InterfaceIndex $index -AddressFamily IPv4 -IPAddress $address.ip -PrefixLength $address.prefix | Out-Null
                $created.Add($address.ip)
            } elseif ($old.PrefixLength -ne $address.prefix) {
                $changed.Add(@{ ip = $address.ip; prefix = $old.PrefixLength })
                $old | Set-NetIPAddress -PrefixLength $address.prefix | Out-Null
            }
        }
        $deadline = [DateTime]::UtcNow.AddSeconds(8)
        do {
            $pending = $false
            foreach ($address in $addresses) {
                $row = Current-Address $address.ip
                if ($row.AddressState -in @('Duplicate', 'Invalid')) { throw "IPv4 conflict: $($address.ip)" }
                if ($row.AddressState -ne 'Preferred' -or $row.PrefixLength -ne $address.prefix) { $pending = $true }
            }
            if ($pending) { Start-Sleep -Milliseconds 200 }
        } while ($pending -and [DateTime]::UtcNow -lt $deadline)
        if ($pending) { throw 'Windows did not mark all configured addresses as usable.' }

        $routes = @(Default-Routes)
        if ($changedDhcp) {
            $leasedRoutes = @($routes | Where-Object Protocol -eq Dhcp)
            if ($leasedRoutes.Count) {
                $changedRoutes = $true
                $leasedRoutes | Remove-NetRoute -Confirm:$false
                $routes = @($routes | Where-Object Protocol -ne Dhcp)
            }
        }
        if ($request.gateway -and !($routes | Where-Object NextHop -eq $request.gateway)) {
            $changedRoutes = $true
            New-NetRoute -InterfaceIndex $index -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -NextHop $request.gateway | Out-Null
        }
        $obsolete = @($routes | Where-Object NextHop -ne $request.gateway)
        if ($obsolete.Count) {
            $changedRoutes = $true
            $obsolete | Remove-NetRoute -Confirm:$false
        }
    }
    if ($null -ne $request.dns) {
        $changedDns = $true
        Write-Dns $request.dns
    }
    $after = Read-State
    if ($addresses.Count) {
        $expected = @($request.gateway | Where-Object { $_ })
        if ($after.dhcp -or $after.gateways.Count -ne $expected.Count -or ($expected.Count -and $after.gateways[0] -ne $expected[0])) {
            throw 'Windows did not retain the requested static mode or IPv4 default gateway.'
        }
    }
    $after | ConvertTo-Json -Depth 6 -Compress
} catch {
    $failure = $_.Exception.Message
    $rollbackErrors = @()
    foreach ($ip in $created) {
        try { Current-Address $ip | Remove-NetIPAddress -Confirm:$false } catch { $rollbackErrors += $_.Exception.Message }
    }
    foreach ($old in $changed) {
        try { Current-Address $old.ip | Set-NetIPAddress -PrefixLength $old.prefix | Out-Null } catch { $rollbackErrors += $_.Exception.Message }
    }
    if ($changedRoutes) {
        try {
            Default-Routes | Remove-NetRoute -Confirm:$false
            foreach ($route in $originalRoutes | Where-Object Protocol -ne Dhcp) {
                New-NetRoute -InterfaceIndex $index -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -NextHop $route.NextHop -RouteMetric $route.RouteMetric | Out-Null
            }
        } catch { $rollbackErrors += $_.Exception.Message }
    }
    if ($changedDhcp) {
        try { Set-NetIPInterface -InterfaceIndex $index -AddressFamily IPv4 -Dhcp Enabled | Out-Null } catch { $rollbackErrors += $_.Exception.Message }
    }
    if ($changedDns) {
        try {
            if ($before.dns_static) { Write-Dns $before.dns } else { Write-Dns @() }
        } catch { $rollbackErrors += $_.Exception.Message }
    }
    if ($rollbackErrors.Count) { throw "$failure`nRollback: $($rollbackErrors -join '; ')" }
    throw $failure
}
