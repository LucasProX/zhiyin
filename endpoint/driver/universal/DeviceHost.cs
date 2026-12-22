// Standalone .NET Framework x64 broker. Read-only inventory never elevates.
// The interactive user owns the microphone test. Only the short-lived child
// handling a pinned plan can change the device registration.
using System;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Text;
using System.Collections.Generic;
using System.Diagnostics;
using System.Threading;
using System.Threading.Tasks;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Security.AccessControl;
using System.Web.Script.Serialization;
using Microsoft.Win32.SafeHandles;

namespace Lilt.Deployment {
    internal static class DeviceHost {
        [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe,out uint id);
        [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe,out uint id);
        static readonly string Self=System.Reflection.Assembly.GetExecutingAssembly().Location;
        static readonly string Owner=WindowsIdentity.GetCurrent().User.Value;
        static bool Elevated=>new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
        static readonly JavaScriptSerializer Json=new JavaScriptSerializer();
        static string Pin=>BuildPin.Value;
        static bool IsPin(string s)=>s!=null && s.Length==64 && s.All(ch=>(ch>='0'&&ch<='9')||(ch>='A'&&ch<='F'));
        static string Cleanup(string reason) {
            switch(reason) {
                case "SignatureRequired":case "BadPayload":case "Busy":case "Cancelled":case "Changed":case "NoCallback":
                case "CannotRegister":case "CannotRestore":case "DifferentImage":case "ImageInUse":case "ImageNeedsReview":
                case "PlanExpired":case "ReviewRecovery":case "Timeout":case "ElevationCancelled":case "UserMismatch":
                case "Occupied":case "NoTargets":case "PeerDisconnected":case "ControllerMissing":case "AdminSession":
                case "PayloadBlocked":case "NoRecoveryRecord":return reason;
                default:return "SetupFailed";
            }
        }
        static DevicePlan[] Inventory() {
            using(var h=new RegistryTransaction(false))return InventoryReader.Scan(h,Owner,CaptureImage.PathName,Pin,DriverInventory.Get);
        }
        static string Stamp(DevicePlan[] rows)=>InventoryReader.Stamp(rows,Owner,Pin);
        static object Report(DevicePlan[] rows,bool includeInternal) {
            return new {stamp=includeInternal?Stamp(rows):null, canInstall=CaptureImage.Supplied, inventoryOnly=true,
                captureStarted=false, graphVerified=false, defaultsChanged=false,
                candidates=rows.Count(x=>x.Candidate), removable=rows.Count(x=>x.CanRemove),
                devices=rows.Select(p=>new {id=includeInternal?p.Id:null,name=p.Name,bus=p.Bus,driver=p.Driver,version=p.Version,
                    strategy=p.Strategy,reason=p.Reason,state=p.State,canRemove=p.CanRemove,candidate=p.Candidate,
                    fingerprint=includeInternal?p.Fingerprint:null}).ToArray()};
        }
        static T Timed<T>(Task<T> task,int seconds) {
            if(!task.Wait(TimeSpan.FromSeconds(seconds)))throw new IOException("Timeout");
            return task.GetAwaiter().GetResult();
        }
        static string Read(StreamReader reader,int limit=60) {
            var s=Timed(reader.ReadLineAsync(),limit);
            if(string.IsNullOrEmpty(s)||s.Length>4096) throw new IOException("PeerDisconnected");
            return s;
        }
        [DllImport("advapi32.dll",SetLastError=true)]
        static extern bool OpenProcessToken(IntPtr process,uint access,out IntPtr token);
        [DllImport("kernel32.dll",SetLastError=true)]static extern bool CloseHandle(IntPtr handle);
        static void CheckPeer(uint pid) {
            using(var process=Process.GetProcessById(checked((int)pid))) {
                if(!OpenProcessToken(process.Handle,8,out var token))throw new IOException("UserMismatch");
                try {
                    using(var identity=new WindowsIdentity(token))
                        if(identity.User?.Value!=Owner)throw new IOException("UserMismatch");
                } finally {CloseHandle(token);}
                if(process.SessionId!=Process.GetCurrentProcess().SessionId ||
                    !string.Equals(Path.GetFullPath(process.MainModule.FileName),Path.GetFullPath(Self),StringComparison.OrdinalIgnoreCase))
                    throw new IOException("UserMismatch");
            }
        }
        static string Pipe(string token)=>"Lilt.Capture."+token;
        static int Stage(string[] args) {
            if(!CaptureImage.Supplied || args.Length!=5 || !Elevated || !Guid.TryParseExact(args[1],"N",out _) || !uint.TryParse(args[2],out var pid) ||
                (args[3]!="attach"&&args[3]!="detach") || !IsPin(args[4]))return 7;
            if(!RegistryTransaction.IsConsoleOwner(Owner,Process.GetCurrentProcess().SessionId))return 8;
            CheckPeer(pid);
            using(var client=new NamedPipeClientStream(".",Pipe(args[1]),PipeDirection.InOut,PipeOptions.Asynchronous,TokenImpersonationLevel.Identification)) {
                client.Connect(12000);
                if(!GetNamedPipeServerProcessId(client.SafePipeHandle,out var server)||server!=pid)return 9;
                var input=new StreamReader(client,new UTF8Encoding(false));
                var output=new StreamWriter(client,new UTF8Encoding(false)){AutoFlush=true};
                string Ask(string message,int timeout=60){output.WriteLine(message);return Read(input,timeout);}
                bool Idle()=>Ask("IDLE",20)=="idle";
                Proof Verify(string id) {
                    var response=Ask("PROBE "+id,65);
                    switch(response){
                        case "ok":return Proof.Passed;case "unloaded":return Proof.NoCallback;
                        case "busy":return Proof.Busy;case "cancel":return Proof.Cancelled;
                        default:return Proof.Failed;
                    }
                }
                try {
                    if(Ask("HELLO "+Owner,10)!="continue")throw new IOException("UserMismatch");
                    using(var single=new Mutex(false,@"Local\Lilt.Capture.Install.v1")) {
                        bool held=false;
                        try {
                            try{held=single.WaitOne(0);}catch(AbandonedMutexException){held=true;}
                            if(!held)throw new IOException("Occupied");
                            bool attach=args[3]=="attach";
                            var rows=Inventory();
                            if(Stamp(rows)!=args[4])throw new IOException("PlanExpired");
                            var all=rows.Where(x=>attach?x.Candidate:x.CanRemove).ToArray();
                            if(all.Length==0)throw new IOException("NoTargets");
                            if(!Idle())throw new IOException("Busy");
                            using(var image=new CaptureImage()) {
                                if(attach)image.Prepare();
                                foreach(var row in all) {
                                    string answer;
                                    try {
                                        using(var h=new RegistryTransaction(row.Id,row.Native)) {
                                            Func<DriverIdentity> current=()=>DriverInventory.Get(row.Id);
                                            answer=attach?
                                                Adaptive.Attach(h,row.Id,row.Fingerprint,Owner,CaptureImage.PathName,Pin,current,Idle,()=>Verify(row.Id)):
                                                Adaptive.Detach(h,row.Id,row.Fingerprint,Owner,CaptureImage.PathName,Pin,current,Idle);
                                            if(answer=="Verified"||answer=="VerifiedWave")image.Keep();
                                        }
                                    } catch(AggregateException){throw new IOException("ReviewRecovery");}
                                    catch(UnauthorizedAccessException){answer="AccessDenied";}
                                    catch(System.ComponentModel.Win32Exception){answer="AccessDenied";}
                                    output.WriteLine("RESULT "+row.Id+" "+answer);
                                    if(answer=="Busy"||answer=="Cancelled"||answer=="Changed")break;
                                }
                            }
                        } finally {if(held)single.ReleaseMutex();}
                    }
                    output.WriteLine("DONE");return 0;
                } catch(Exception e) {
                    try{output.WriteLine("ERROR "+Cleanup(e.Message));}catch(IOException){}
                    return 2;
                }
            }
        }
        static object Coordinate(string action,string stamp) {
            if(Elevated)throw new IOException("AdminSession");
            if(!CaptureImage.Supplied)throw new IOException("SignatureRequired");
            if(!IsPin(stamp))throw new IOException("PlanExpired");
            var rows=Inventory();
            if(Stamp(rows)!=stamp)throw new IOException("PlanExpired");
            var selected=rows.Where(x=>action=="attach"?x.Candidate:x.CanRemove).ToArray();
            if(selected.Length==0)throw new IOException("NoTargets");
            var token=Guid.NewGuid().ToString("N");
            var acl=new PipeSecurity();
            acl.SetAccessRuleProtection(true,false);
            acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(Owner),PipeAccessRights.FullControl,AccessControlType.Allow));
            using(var pipe=new NamedPipeServerStream(Pipe(token),PipeDirection.InOut,1,PipeTransmissionMode.Byte,PipeOptions.Asynchronous,4096,4096,acl)) {
                var wait=pipe.WaitForConnectionAsync();
                var info=new ProcessStartInfo(Self,"--stage "+token+" "+Process.GetCurrentProcess().Id+" "+action+" "+stamp){
                    UseShellExecute=true,Verb="runas",WindowStyle=ProcessWindowStyle.Hidden,
                    WorkingDirectory=Environment.SystemDirectory
                };
                Process child;
                try{child=Process.Start(info);}
                catch(System.ComponentModel.Win32Exception e) when(e.NativeErrorCode==1223){throw new IOException("ElevationCancelled");}
                using(child) {
                    if(child==null || !wait.Wait(18000))throw new IOException("Timeout");
                    if(!GetNamedPipeClientProcessId(pipe.SafePipeHandle,out var pid) || pid!=child.Id)throw new IOException("UserMismatch");
                    var input=new StreamReader(pipe,new UTF8Encoding(false));
                    var output=new StreamWriter(pipe,new UTF8Encoding(false)){AutoFlush=true};
                    if(Read(input,10)!="HELLO "+Owner)throw new IOException("UserMismatch");
                    output.WriteLine("continue");
                    var outcomes=new List<object>();
                    int count=0;
                    while(true) {
                        var request=Read(input,75);
                        if(request=="DONE")break;
                        if(request.StartsWith("ERROR ",StringComparison.Ordinal))throw new IOException(request.Substring(6));
                        var parts=request.Split(' ');
                        if(parts.Length==3 && parts[0]=="RESULT" && count<selected.Length && selected[count].Id==parts[1]) {
                            outcomes.Add(new {name=selected[count].Name,state=parts[2]});count++;continue;
                        }
                        if(request!="IDLE" && !(action=="attach" && count<selected.Length && request=="PROBE "+selected[count].Id))
                            throw new IOException("PlanExpired");
                        Console.WriteLine(request);Console.Out.Flush();
                        var answer=Timed(Task.Run(()=>Console.ReadLine()),60);
                        if(answer==null)throw new IOException("PeerDisconnected");
                        output.WriteLine(new[]{"idle","busy","ok","unloaded","failed","cancel"}.Contains(answer)?answer:"cancel");
                    }
                    if(!child.WaitForExit(8000)||child.ExitCode!=0)throw new IOException("SetupFailed");
                    return new {results=outcomes.ToArray(),planned=selected.Length};
                }
            }
        }
        static int Main(string[] args) {
            Console.OutputEncoding=new UTF8Encoding(false);
            try {
                if(!Environment.Is64BitProcess)throw new IOException("InvalidPlatform");
                if(args.Length==1 && (args[0]=="--inventory"||args[0]=="--internal")) {
                    Console.WriteLine(Json.Serialize(Report(Inventory(),args[0]=="--internal")));return 0;
                }
                if(args.Length>0 && args[0]=="--stage")return Stage(args);
                if(args.Length==2 && (args[0]=="--attach"||args[0]=="--detach")) {
                    Console.WriteLine(Json.Serialize(Coordinate(args[0].Substring(2),args[1])));return 0;
                }
                throw new IOException("NoTargets");
            } catch(Exception e) {
                Console.WriteLine(Json.Serialize(new {error=Cleanup(e.Message)}));return 2;
            }
        }
    }
}
