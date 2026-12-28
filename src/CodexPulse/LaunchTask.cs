using System.Diagnostics.Eventing.Reader;
using System.Security.Principal;
namespace CodexPulse;

// Let Task Scheduler watch package activation for the current Windows user.
internal static class LaunchTask
{
    internal const string Caption="随 Codex 启动";
    const string LegacyDescription="Y001 Codex Pulse — follow the current desktop window at launch.";
    const string Description=Program.Name+" — follow the current desktop window at launch.";
    const string Channel="Microsoft-Windows-AppModel-Runtime/Admin";
    const string Filter="*[System[EventID=201] and EventData[Data[@Name='ApplicationName']='OpenAI.Codex_2p2nqsd0c76g0!App' and (Data[@Name='ImageName']='ChatGPT.exe' or Data[@Name='ImageName']='Codex.exe')]]";
    const string Subscription="<QueryList><Query Id='0' Path='"+Channel+"'><Select Path='"+Channel+"'>"+Filter+"</Select></Query></QueryList>";
    internal static void EnableOnFirstRun()
    {
        if (!Preferences.TryInitialize()) return;
        try { Configure(true, firstRun: true); }
        catch (Exception error) { System.Diagnostics.Debug.WriteLine(error); }
    }

    internal static bool Enabled(){
        try{return Configure(null);}
        catch(Exception){return false;}
    }
    internal static bool Change(bool enable){
        try{return Configure(enable);}
        catch(Exception ex){
            MessageBox.Show($"未能更改自动启动设置。仍可手动运行 {Program.Name}。\n\n{ex.Message}",Caption,MessageBoxButton.OK,MessageBoxImage.Warning);
            return Enabled();
        }
    }
    internal static bool Configure(bool? wanted, bool firstRun = false){
        using var identity=WindowsIdentity.GetCurrent();
        string sid=identity.User?.Value??throw new InvalidOperationException("无法识别当前 Windows 用户。");
        string name="Y001 Codex Pulse - "+sid;
        string exe=Environment.ProcessPath??throw new InvalidOperationException("无法确定程序位置。");
        dynamic service=Activator.CreateInstance(Type.GetTypeFromProgID("Schedule.Service",true)!)!;
        service.Connect();
        dynamic root=service.GetFolder(@"\");
        dynamic? previous=null;
        try{previous=root.GetTask(name);}
        catch(Exception e) when(e.HResult==unchecked((int)0x80070002)){ }
        if(previous!=null){
            dynamic def=previous.Definition;
            if((def.RegistrationInfo.Description!=Description && def.RegistrationInfo.Description!=LegacyDescription) || def.Actions.Count!=1 ||
               def.Actions.Item(1).Type!=0 || def.Actions.Item(1).Arguments!="--follow")
                throw new InvalidOperationException("存在同名的其他计划任务，已保留原设置。");
            if(firstRun)return false;
            if(wanted==null)return previous.Enabled && def.Triggers.Count==1 &&
                def.Triggers.Item(1).Type==0 && def.Triggers.Item(1).Enabled &&
                string.Equals((string)def.Actions.Item(1).Path,exe,StringComparison.OrdinalIgnoreCase);
        }
        if(wanted!=true){
            if(wanted==false && previous!=null)root.DeleteTask(name,0);
            return false;
        }
        if(!string.Equals(Path.GetFileName(exe),Program.Executable,StringComparison.OrdinalIgnoreCase) || Path.GetPathRoot(exe)?.Length!=3)
            throw new InvalidOperationException($"请在固定的本地文件夹中运行 {Program.Executable}。");
        using(var log=new EventLogConfiguration(Channel)){
            if(!log.IsEnabled)throw new InvalidOperationException("这台电脑未启用应用启动事件日志。");
        }
        dynamic task=service.NewTask(0);
        task.RegistrationInfo.Description=Description;
        task.Principal.UserId=sid;
        task.Principal.LogonType=3; // TASK_LOGON_INTERACTIVE_TOKEN
        task.Principal.RunLevel=0;
        task.Settings.DisallowStartIfOnBatteries=false;
        task.Settings.StopIfGoingOnBatteries=false;
        task.Settings.ExecutionTimeLimit="PT0S";
        task.Settings.MultipleInstances=2; // IgnoreNew
        dynamic trigger=task.Triggers.Create(0);
        trigger.Subscription=Subscription;
        dynamic action=task.Actions.Create(0);
        action.Path=exe;
        action.WorkingDirectory=Path.GetDirectoryName(exe);
        action.Arguments="--follow";
        root.RegisterTaskDefinition(name,task,previous==null?2:4,sid,null,3);
        return true;
    }

    internal static void AddMenu(ContextMenu menu){
        var toggle=new MenuItem{Header=Caption,IsCheckable=true,
            ToolTip="由 Windows 任务计划程序在当前用户启动商店版 Codex 时运行，关闭主窗口后退出。"};
        menu.Opened+=(_,_)=>toggle.IsChecked=Enabled();
        toggle.Click+=(_,_)=>toggle.IsChecked=Change(toggle.IsChecked);
        menu.Items.Add(toggle);
    }
}
