$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$errors = @()
$tasks = try { @(Get-ScheduledTask -ErrorAction SilentlyContinue -ErrorVariable errors) }
catch { $errors = @($_); @() }
foreach ($task in $tasks) {
    $logon = @($task.Triggers | Where-Object { $_.CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger' })
    if (!$logon.Count) { continue }
    $triggers = foreach ($trigger in $task.Triggers) {
        "$($trigger.CimClass.CimClassName) Enabled=$($trigger.Enabled) User=$($trigger.UserId)"
    }
    $commands = foreach ($action in $task.Actions) {
        if ($action.Execute) { "$($action.Execute) $($action.Arguments)" }
        else { "$($action.CimClass.CimClassName) $($action.ClassId)" }
    }
    [ordered]@{
        name = $task.TaskName
        path = $task.TaskPath + $task.TaskName
        enabled = [bool]$task.Settings.Enabled
        command = $commands -join ' | '
        context = "Account=$($task.Principal.UserId)$($task.Principal.GroupId)  State=$($task.State)  Triggers=$($triggers -join ', ')"
    } | ConvertTo-Json -Compress
}
if ($errors.Count) {
    [ordered]@{ missing = 'TaskScheduler' } | ConvertTo-Json -Compress
}

# Packaged startup tasks are manifest extensions, separate from scheduled
# tasks. The user's current choice takes precedence over manifest defaults.
$base = 'HKEY_CURRENT_USER\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData'
$incomplete = $false
try { $packages = Get-AppxPackage -PackageTypeFilter Main }
catch { $packages = @(); $incomplete = $true }
foreach ($package in $packages) {
    try {
        $manifest = Get-AppxPackageManifest -Package $package.PackageFullName
        $extensions = $manifest.SelectNodes("//*[local-name()='Extension' and @Category='windows.startupTask']")
        foreach ($ext in $extensions) {
            foreach ($task in $ext.SelectNodes("./*[local-name()='StartupTask']")) {
                $id = $task.GetAttribute('TaskId')
                if (!$id) { continue }
                $path = "$base\$($package.PackageFamilyName)\$id"
                $state = $null
                try { $state = [Microsoft.Win32.Registry]::GetValue($path, 'State', $null) }
                catch { $incomplete = $true }
                if ($state -isnot [int]) { $state = $null }
                $name = $task.GetAttribute('DisplayName')
                if (!$name -or $name -like 'ms-resource:*') { $name = $package.Name }
                $exe = $ext.GetAttribute('Executable')
                if (!$exe) { $exe = $ext.ParentNode.ParentNode.GetAttribute('Executable') }
                [ordered]@{
                    name = $name
                    path = $path
                    state = $state
                    command = [string]$exe
                    context = "Package=$($package.Name) TaskId=$id State=$state"
                } | ConvertTo-Json -Compress
            }
        }
    } catch { $incomplete = $true }
}
if ($incomplete) {
    [ordered]@{ missing = 'StartupTask' } | ConvertTo-Json -Compress
}
