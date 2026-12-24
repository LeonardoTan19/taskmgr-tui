$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$errors = @()
$tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue -ErrorVariable errors)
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
if ($errors.Count) { exit 2 }
