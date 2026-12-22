// Independent, offline x64 check. The writer, elevation broker, DLL payload
// and audio capture libraries are deliberately absent from this executable.
using System;
using System.IO;
using System.Text;
using System.Linq;
using System.Drawing;
using System.Windows.Forms;
using System.Security.Principal;
using System.Collections.Generic;
using System.Web.Script.Serialization;
using Microsoft.Win32;

namespace Lilt.Deployment {
    internal sealed class ReadOnlyHive : IHive {
        public Node Read(string path) {
            using(var key=Registry.LocalMachine.OpenSubKey(path,false)){
                if(key==null)return null;
                var n=new Node{Children=key.GetSubKeyNames()};
                foreach(string k in key.GetValueNames()){
                    var kind=key.GetValueKind(k);
                    object value=key.GetValue(k,null,RegistryValueOptions.DoNotExpandEnvironmentNames);
                    n.Add(k,new Field(kind,value));
                }
                return n;
            }
        }
        public void Create(string path,Node n)=>throw new NotSupportedException();
        public void SetNew(string path,Node n)=>throw new NotSupportedException();
        public void Remove(string path,Node n,bool delete)=>throw new NotSupportedException();
    }

    internal sealed class CheckResult {
        public DevicePlan[] Inputs=Array.Empty<DevicePlan>();
        public string Error="";
        public int WindowsBuild;
        public bool? WebView,English;
        static string Read(RegistryKey hive,string path,string name){
            using(var k=hive.OpenSubKey(path,false))
                return k?.GetValue(name,null,RegistryValueOptions.DoNotExpandEnvironmentNames) as string;
        }
        static bool? DesktopEnglish(){
            try {
                bool found=false;
                foreach(var hive in new[]{Registry.LocalMachine,Registry.CurrentUser}){
                    const string token=@"SOFTWARE\Microsoft\Speech\Voices\Tokens";
                    using(var all=hive.OpenSubKey(token,false)){
                        if(all==null)continue;
                        foreach(string voice in all.GetSubKeyNames()) {
                            string langs=Read(hive,token+"\\"+voice+@"\Attributes","Language")??"";
                            found|=langs.Split(';').Any(s=>int.TryParse(s,System.Globalization.NumberStyles.HexNumber,
                                System.Globalization.CultureInfo.InvariantCulture,out var id)&&new[]{0x409,0x809,0xc09,0x1009,0x4009}.Contains(id));
                        }
                    }
                }
                return found;
            } catch(Exception){return null;}
        }
        static bool? WebViewPresent(){
            try {
                const string client=@"\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
                foreach(var hive in new[]{Registry.LocalMachine,Registry.CurrentUser})
                    foreach(string dir in new[]{@"SOFTWARE\WOW6432Node","SOFTWARE"})
                        if(Version.TryParse(Read(hive,dir+client,"pv"),out var v)&&v.Major>0)return true;
                return false;
            } catch(Exception){return null;}
        }
        internal static CheckResult Scan(){
            var result=new CheckResult{WebView=WebViewPresent(),English=DesktopEnglish()};
            try{int.TryParse(Read(Registry.LocalMachine,@"SOFTWARE\Microsoft\Windows NT\CurrentVersion","CurrentBuildNumber"),out result.WindowsBuild);}
            catch(Exception){}
            try{
                var hive=new ReadOnlyHive();
                if(hive.Read(CapturePlan.Capture)==null)throw new IOException();
                string path=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"Lilt","Audio","LiltCaptureUniversal.dll");
                using(var current=WindowsIdentity.GetCurrent()){
                    result.Inputs=InventoryReader.Scan(hive,current.User.Value,path,"",DriverInventory.Get);
                }
            }catch(Exception){result.Error="InventoryUnavailable";}
            return result;
        }
        internal int Linked=>Inputs.Count(x=>x.State=="Bound"||x.State=="Pilot");
        internal int Candidates=>Inputs.Count(x=>x.Candidate);
        static string Family(string name) {
            switch((name??"").ToLowerInvariant()){
                case "usbaudio":case "usbaudio2":case "hdaudbus":case "hdaudio":case "bthhfaud":
                    return name.ToLowerInvariant();
                default:return "other";
            }
        }
        // Copy only derived classification codes and coarse runtime flags. No user,
        // driver string, friendly name, fingerprint, endpoint GUID, timestamp or SID.
        internal string Export() {
            var rows=Inputs.Select(p=>new {
                bus=p.Bus??"Other",driverFamily=Family(p.Driver),category=p.State,strategy=p.Strategy,
                reason=p.Reason,canAttempt=p.Candidate,graphVerified=false
            }).OrderBy(p=>p.bus).ThenBy(p=>p.reason).ThenBy(p=>p.driverFamily).ToArray();
            return new JavaScriptSerializer().Serialize(new {
                schema="lilt-compatibility/1",platform="windows-x64",windowsBuild=WindowsBuild,
                webViewRegistered=WebView,desktopEnglishRegistered=English,
                inventoryOnly=true,captureStarted=false,graphVerified=false,gameVerified=false,
                settingsChanged=false,installAttempted=false,error=Error,
                registered=Linked,candidates=Candidates,inputs=rows
            });
        }
        internal static string Description(DevicePlan p) {
            switch(p.Reason){
                case "ProtectedStarPilot":return "已登记专用音效，需在 zhiyin 内回读";
                case "IncompletePilotModes":return "专用音效的录音模式不完整，暂不接入";
                case "PilotRawUnavailable":return "无法确认专用组件需要的原始录音通道";
                case "PilotIdentityMismatch":return "专用音效与设备或驱动不匹配，保留原设置";
                case "AudioGraphNotVerified":return "已登记通用音效，需在 zhiyin 内回读";
                case "HeadsetCaptureOnly":return "已识别蓝牙耳麦，仅可尝试适配录音端，尚未接入";
                case "EnhancementsDisabled":return "系统音效已关闭，暂不接入";
                case "UnverifiedHfpPair":case "HandsFreeProxyMismatch":case "NativeWaveConflict":return "无法确认蓝牙免提通道，保留原设置";
                case "UnsupportedBusOrJack":return p.Bus=="ROOT"?"虚拟或软件输入，跳过":"暂不支持此类输入";
                case "LegacyAudioEffects":case "ModeInUse":case "CompositeModeInUse":return "原厂音效已占用，保留原设置";
                case "AlternateEffectSet":case "ExistingOrUnknownEffects":case "ExistingEffectPackOrComponent":return "现有增强组件需要单独验证";
                case "DriverIdentityUnavailable":case "DriverIdentityChanged":case "ContainerMismatch":return "无法确认驱动与麦克风的对应关系";
                case "InventoryUnavailable":case "MissingEndpointOrFxStore":return "无法读取完整的设备音效信息";
                case "DifferentOwnerOrDeviceOrSchema":case "ReceiptOrSettingsChanged":case "IncompleteBinding":
                case "UnknownBinding":case "OtherOwnerOrUnknownBinding":case "UnownedRegistration":
                case "SharedRegistrationChanged":case "EndpointEffectsChanged":case "UnownedWave":
                    return "现有配置与适配记录不一致，保留原设置";
                case "MalformedAdjacentModes":case "MalformedAdjacentEffect":case "ConflictingAdjacentEffects":
                case "DifferentAssociation":return "原厂的音效配置不能安全共用，保留原设置";
                case "OwnerSidUnsupported":return "暂时无法为此账户适配麦克风";
                case "Inactive":return "设备已断开，连接后请重新检查";
                case "DifferentImage":return "已安装的音效版本不同，保留原设置";
            }
            if(p.Candidate)return "可尝试适配，仍需受信任组件和实际回读";
            return "暂不支持此配置，已保留原设置";
        }
    }

    internal sealed class Compatibility : Form {
        static readonly Color Ink=Color.FromArgb(27,39,65),Muted=Color.FromArgb(84,103,135),
            Blue=Color.FromArgb(17,108,226),Paper=Color.FromArgb(245,248,254);
        readonly Label heading,subline,footer;
        readonly Panel devices;
        readonly Button copy,save,refresh;
        readonly Timer changeTimer;
        bool scanning,scanAgain;
        string json;
        Label TextAt(Control parent,string text,int x,int y,int width,int height,float size,Color color,bool bold=false){
            var label=new Label{Text=text,ForeColor=color,Location=new Point(x,y),Size=new Size(width,height),
                Font=new Font("Microsoft YaHei UI",size,bold?FontStyle.Bold:FontStyle.Regular),
                TextAlign=ContentAlignment.MiddleLeft,UseMnemonic=false,AutoEllipsis=true};
            parent.Controls.Add(label);return label;
        }
        Button ActionAt(string text,int x,int width,bool primary=false){
            var b=new Button{Text=text,Location=new Point(x,515),Size=new Size(width,42),FlatStyle=FlatStyle.Flat,
                BackColor=primary?Blue:Color.White,ForeColor=primary?Color.White:Blue,Cursor=Cursors.Hand,
                UseVisualStyleBackColor=false};
            b.FlatAppearance.BorderSize=0;Controls.Add(b);return b;
        }
        static string Flag(bool? b)=>b==true?"已登记":b==false?"未找到":"无法确认";
        void ShowResult(CheckResult result){
            json=result.Export();
            heading.Text=result.Error!=""?"未能读取录音设备":result.Inputs.Length==0?"没有可用录音输入":
                "已登记 "+result.Linked+" 个  ·  可尝试适配 "+result.Candidates+" 个";
            subline.Text=(result.WindowsBuild>0?"Windows "+result.WindowsBuild:"Windows x64")+
                "     WebView2 "+Flag(result.WebView)+"     系统英语语音 "+Flag(result.English);
            devices.SuspendLayout();
            while(devices.Controls.Count>0)devices.Controls[0].Dispose();
            devices.AutoScrollPosition=Point.Empty;
            int i=0;
            foreach(var d in result.Inputs.OrderBy(x=>x.State=="Skipped"?2:x.Candidate?0:1)){
                var card=new Panel{Location=new Point(0,i++*84),Size=new Size(534,77),BackColor=Color.White};
                devices.Controls.Add(card);
                string name=string.IsNullOrWhiteSpace(d.Name)?"麦克风":d.Name.Replace('\r',' ').Replace('\n',' ');
                TextAt(card,name,15,8,380,29,10.2f,Ink,true);
                TextAt(card,d.Bus=="HFP"?"蓝牙免提":d.Bus=="ROOT"?"软件输入":d.Bus??"未知",395,9,121,27,9,Blue).TextAlign=ContentAlignment.MiddleRight;
                TextAt(card,CheckResult.Description(d),15,38,505,27,9,Muted);
            }
            if(i==0)TextAt(devices,result.Error==""?"连接麦克风后，点击「重新检查」。":"本次读取失败，未改动任何设备。",10,30,505,40,10,Muted);
            devices.ResumeLayout();
            footer.Text="只读取本机信息。报告不含设备名称或唯一标识，不会自动上传。";
            copy.Enabled=save.Enabled=refresh.Enabled=true;
        }
        protected override void WndProc(ref Message m){
            // Windows broadcasts a group of changes while Bluetooth profiles
            // connect. Only re-read the inventory when the group settles.
            if(m.Msg==0x0219 && changeTimer!=null && Visible && !Disposing){
                changeTimer.Stop();changeTimer.Start();
            }
            base.WndProc(ref m);
        }
        async void Reload(){
            if(scanning){scanAgain=true;return;}
            scanning=true;
            copy.Enabled=save.Enabled=refresh.Enabled=false;heading.Text="正在检查本机录音输入…";
            try{
                do{
                    scanAgain=false;
                    var result=await System.Threading.Tasks.Task.Run(()=>CheckResult.Scan());
                    if(IsDisposed||Disposing)return;
                    if(!scanAgain)ShowResult(result);
                }while(scanAgain);
            }finally{scanning=false;}
        }
        protected override void Dispose(bool disposing){
            if(disposing && changeTimer!=null)changeTimer.Dispose();
            base.Dispose(disposing);
        }
        Compatibility(bool preview=false){
            Text="zhiyin · 麦克风兼容性检查";
            Icon=Icon.ExtractAssociatedIcon(Application.ExecutablePath);
            AutoScaleMode=AutoScaleMode.Dpi;AutoScaleDimensions=new SizeF(96,96);
            Font=new Font("Microsoft YaHei UI",10f);
            FormBorderStyle=FormBorderStyle.FixedSingle;StartPosition=FormStartPosition.CenterScreen;
            MaximizeBox=false;ClientSize=new Size(610,580);BackColor=Paper;
            TextAt(this,"zhiyin   /   麦克风兼容性",30,18,380,32,11,Blue,true);
            TextAt(this,"离线 · 不开麦",430,18,145,32,9,Muted).TextAlign=ContentAlignment.MiddleRight;
            heading=TextAt(this,"正在读取设备…",28,55,557,48,17,Ink,true);
            subline=TextAt(this,"",31,107,550,29,9,Muted);
            devices=new Panel{Location=new Point(30,151),Size=new Size(555,259),AutoScroll=true}; Controls.Add(devices);
            TextAt(this,"能否发送译音，还需在 zhiyin 内运行普通录音和通信录音回读。",31,422,549,27,9,Ink);
            footer=TextAt(this,"",31,453,549,34,9,Muted);
            refresh=ActionAt("重新检查",30,117);copy=ActionAt("复制报告",316,119);save=ActionAt("保存报告…",448,132,true);
            refresh.Click+=(s,e)=>Reload();
            copy.Click+=(s,e)=>{try{Clipboard.SetText(json);footer.Text="已复制匿名报告，可粘贴给项目维护者。";}catch(Exception){footer.Text="剪贴板正忙，请重试或保存报告。";}};
            save.Click+=(s,e)=>{
                using(var dialog=new SaveFileDialog{AddExtension=true,DefaultExt="json",FileName="zhiyin-compatibility.json",Filter="JSON 文件|*.json",OverwritePrompt=true}){
                    if(dialog.ShowDialog(this)!=DialogResult.OK)return;
                    try{File.WriteAllText(dialog.FileName,json,new UTF8Encoding(false));footer.Text="检查报告已保存到所选位置。";}
                    catch(Exception){footer.Text="未能保存报告，请选择其他位置。";}
                }
            };
            if(!preview){
                changeTimer=new Timer{Interval=700};
                changeTimer.Tick+=(s,e)=>{changeTimer.Stop();if(Visible&&!IsDisposed)Reload();};
                Shown+=(s,e)=>Reload();
            }
        }
        [STAThread] static int Main(string[] args){
            if(args.Length==1&&args[0]=="--report"){
                var scan=CheckResult.Scan();
                using(var output=new StreamWriter(Console.OpenStandardOutput(),new UTF8Encoding(false)))output.WriteLine(scan.Export());
                return scan.Error==""?0:2;
            }
            Application.EnableVisualStyles();Application.SetCompatibleTextRenderingDefault(false);
#if COMPAT_PREVIEW
            if(args.Length==2&&args[0]=="--preview"){
                using(var form=new Compatibility(true)){
                    form.Opacity=0;form.ShowInTaskbar=false;form.Show();
                    form.ShowResult(CheckResult.Scan());form.PerformLayout();Application.DoEvents();
                    using(var image=new Bitmap(form.ClientSize.Width,form.ClientSize.Height)){
                        using(var g=Graphics.FromImage(image)){g.Clear(form.BackColor);}
                        foreach(Control item in form.Controls){
                            using(var part=new Bitmap(item.Width,item.Height)){
                                item.DrawToBitmap(part,item.ClientRectangle);
                                using(var g=Graphics.FromImage(image))g.DrawImageUnscaled(part,item.Location);
                            }
                        }
                        image.Save(args[1],System.Drawing.Imaging.ImageFormat.Png);
                    }
                }
                return 0;
            }
#endif
            if(args.Length!=0)return 1;
            Application.Run(new Compatibility());return 0;
        }
    }
}
