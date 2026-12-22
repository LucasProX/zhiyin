// Local before/after comparisons only. No endpoint IDs or property data in the trial log.
using System;
using System.IO;
using System.Linq;
using System.Text;
using System.Security.Cryptography;
namespace Lilt.Deployment {
    public static class HeadsetGuard {
        public const string Product="AirPods Pro - Find My Hands-Free";
        const string Pilot="{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}";
        const string Audio=@"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\";
        public static string State(string id,string owner,string pin,bool bound) {
            using(var h=new RegistryTransaction(false)) {
                var key=CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id);
                if(h.Read(key+@"\Properties")?.Text(CapturePlan.Product)!=Product)
                    throw new IOException("This is not the targeted hands-free product.");
                return HeadsetPlan.Check(h,id,DriverInventory.Get(id),owner,pin,bound);
            }
        }
        // All other capture and render effects, including nested user stores,
        // are protected. Only the two exact MFX values at the target are omitted.
        public static string ProtectedState(string id,bool includeRoles=true) {
            using(var h=new RegistryTransaction(false))
            using(var buffer=new MemoryStream())
            using(var hash=SHA256.Create()) {
                using(var w=new BinaryWriter(buffer,Encoding.UTF8,true)) {
                    string target=CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id)+@"\FxProperties";
                    void Tree(string path,int depth=0) {
                        if(depth>10)throw new IOException("Unexpected registry depth.");
                        var node=h.Read(path);
                        w.Write(path.ToUpperInvariant());
                        Adaptive.Describe(w,node,DriverIdentity.Same(path,target));
                        if(node==null)return;
                        foreach(var child in node.Children.OrderBy(k=>k,StringComparer.OrdinalIgnoreCase))
                            Tree(path+"\\"+child,depth+1);
                    }
                    foreach(string kind in new[]{"Capture","Render"}) {
                        string root=Audio+kind;
                        foreach(var guid in h.Read(root).Children.OrderBy(k=>k,StringComparer.OrdinalIgnoreCase)) {
                            if(!Guid.TryParseExact(guid,"B",out _))throw new IOException("Unexpected endpoint key.");
                            Tree(root+"\\"+guid+@"\FxProperties");
                        }
                    }
                    string ks=h.Read(CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id)+@"\Properties")?.Text(CapturePlan.Ks);
                    if(!CapturePlan.HandsFree(ks,CapturePlan.HeadsetNode))throw new IOException("No HFP filter.");
                    const string audioInterface="{6994ad04-93ef-11d0-a3cc-00a0c9223196}";
                    string wave=@"SYSTEM\CurrentControlSet\Control\DeviceClasses\"+audioInterface+
                        @"\##?#BTHHFENUM#BthHFPAudio#"+ks.Split('#')[2]+"#"+audioInterface+@"\#Wave\Device Parameters\";
                    Tree(wave+"FX");Tree(wave+"MSFX");
                    Tree(CapturePlan.Com);Tree(CapturePlan.Apo);Tree(@"SOFTWARE\Lilt\Capture");
                    Tree(@"SOFTWARE\Classes\CLSID\"+Pilot);
                    Tree(@"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\"+Pilot);
                    var previous=Path.Combine(Path.GetDirectoryName(HeadsetSlot.Image),"LiltCaptureUniversal.dll");
                    if(File.Exists(previous)) {
                        using(var f=File.OpenRead(previous))w.Write(hash.ComputeHash(f));
                    }
                    if(includeRoles)foreach(var role in LiltTrialAudioState.ReadRoleIds())w.Write(role.ToUpperInvariant());
                }
                return BitConverter.ToString(hash.ComputeHash(buffer.ToArray())).Replace("-","");
            }
        }
        public static void CheckSession(string id,string owner) {
            if(!RegistryTransaction.IsConsoleOwner(owner,System.Diagnostics.Process.GetCurrentProcess().SessionId))
                throw new IOException("Not the active local console user.");
            if(!LiltTrialAudioState.AllCaptureIdle(id))throw new IOException("A recording session is active.");
        }
    }
}
