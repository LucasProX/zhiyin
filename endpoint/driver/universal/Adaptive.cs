// Per-device adapter. The same policy runs in the x64 installer and in
// offline failure-injection tests. This file does not open the registry.
using System;
using System.Collections.Generic;
using System.Linq;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32;
namespace Lilt.Deployment {
    public sealed class DriverIdentity {
        public string Parent, Service, Inf, Version, Container, CaptureContainer, BusProduct;
        public string[] Hardware, Children;
        public bool Healthy, MatchedRender;
        internal string MediaFromPath(string ks) {
            if(ks==null) return null;
            var p=ks.Split('#');
            if(p.Length!=4) return null;
            string bus=p[0].Substring(p[0].LastIndexOf('\\')+1);
            return bus+"\\"+p[1]+"\\"+p[2];
        }
        internal static bool Same(string a,string b) => string.Equals(a,b,StringComparison.OrdinalIgnoreCase);
        public string Validate(string id,string ks,bool bt) {
            if(!Healthy || string.IsNullOrWhiteSpace(Parent) || !Same(MediaFromPath(ks),Parent) ||
               string.IsNullOrWhiteSpace(Inf) || string.IsNullOrWhiteSpace(Service) || string.IsNullOrWhiteSpace(Version) ||
               Hardware==null || Hardware.Length==0 || Children==null ||
               Children.Count(x=>Same(x,@"SWD\MMDEVAPI\"+id))!=1) return "DriverIdentityChanged";
            if(!Guid.TryParse(Container,out var group)||group==Guid.Empty ||
               !Guid.TryParse(CaptureContainer,out var own)||group!=own) return "ContainerMismatch";
            if(!bt) {
                // A hardware service is mandatory. ROOT and SWD are already
                // excluded by the physical KS bus and node check in CapturePlan.
                if(!new[]{"USB","HDAUDIO","INTELAUDIO"}.Any(bus=>Parent.StartsWith(bus+"\\",StringComparison.OrdinalIgnoreCase)))
                    return "UnsupportedBusOrJack";
                return null;
            }
            if(!Same(Service,"BthHFAud") || !Same(Inf,"microsoft_bluetooth_hfp.inf") ||
                !Hardware.Any(x=>Same(x,@"BTHHFENUM\BthHFPAudio")) || !MatchedRender ||
                Children.Length!=2 || Children.Count(x=>x.StartsWith(@"SWD\MMDEVAPI\{0.0.0.00000000}.",StringComparison.OrdinalIgnoreCase))!=1)
                return "UnverifiedHfpPair";
            return null;
        }
        internal void Write(BinaryWriter w) {
            foreach(var s in new[]{Parent,Service,Inf,Version,Container,CaptureContainer}) w.Write(s??"");
            foreach(var items in new[]{Hardware,Children}) {
                w.Write(items?.Length??0);
                if(items!=null)foreach(var s in items.OrderBy(v=>v,StringComparer.OrdinalIgnoreCase))w.Write(s??"");
            }
            w.Write(Healthy);w.Write(MatchedRender);
        }
    }
    public sealed class DevicePlan {
        public string Id, Name, Bus, Strategy, Reason, State, Fingerprint, Driver, Version;
        public bool HandsFree, CanRemove;
        public bool GraphVerified=>false;
        public bool Candidate=>State=="Candidate";
        internal HaloWave Native;
    }
    public enum Proof { Passed, NoCallback, Busy, Failed, Cancelled }
    public static class Adaptive {
        public const string Receipts=@"SOFTWARE\Lilt\Capture\Verified";
        internal static string Receipt(string id)=>Receipts+"\\"+CapturePlan.GuidPart(id);
        static string Root(string id)=>CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id);
        static void WriteField(BinaryWriter w, Field field) {
            w.Write((int)field.Kind);
            if(field.Data is string[] a){w.Write(a.Length);foreach(var s in a)w.Write(s);}
            else if(field.Data is byte[] b){w.Write(b.Length);w.Write(b);}
            else if(field.Data is string s)w.Write(s);
            else if(field.Data is int n)w.Write(n);
            else if(field.Data is long l)w.Write(l);
            else throw new IOException("UnrecognizedPropertyType");
        }
        internal static void Describe(BinaryWriter w, Node node, bool omitMfx=false) {
            if(node==null){w.Write(false);return;}
            w.Write(true);
            var fields=node.Keys.Where(k=>!omitMfx || (!DriverIdentity.Same(k,CapturePlan.Modes)&&!DriverIdentity.Same(k,CapturePlan.Effect)))
                .OrderBy(k=>k,StringComparer.OrdinalIgnoreCase).ToArray();
            w.Write(fields.Length);
            foreach(var key in fields){w.Write(key.ToLowerInvariant());WriteField(w,node[key]);}
            w.Write(node.Children.Length);
            foreach(var child in node.Children.OrderBy(k=>k,StringComparer.OrdinalIgnoreCase))w.Write(child);
        }
        static string Fingerprint(string id,Node props,Node fx,DriverIdentity d,bool owned) {
            using(var mem=new MemoryStream()) {
                using(var w=new BinaryWriter(mem,Encoding.UTF8,true)) {
                    w.Write(id.ToLowerInvariant());
                    d.Write(w);
                    var stable=new Node();
                    foreach(var key in new[]{CapturePlan.Ks,CapturePlan.Jack,CaptureLayout.Selected,CaptureLayout.Current,
                        "{f19f064d-082c-4e27-bc73-6882a1bb8e4c},0","{e4870e26-3cc5-4cd2-ba46-ca0a9a70ed04},0"})
                        if(props.TryGetValue(key,out var f))stable.Add(key,f);
                    Describe(w,stable); Describe(w,fx,owned);
                }
                using(var hash=SHA256.Create())return BitConverter.ToString(hash.ComputeHash(mem.ToArray())).Replace("-","");
            }
        }
        static Node ReceiptData(string owner,string pin,string signature,bool wave)=>new Node{
            ["Schema"]=Field.Int(1),["OwnerSid"]=Field.Text(owner),["Build"]=Field.Text(pin),
            ["Baseline"]=Field.Text(signature),["Wave"]=Field.Int(wave?1:0)
        };
        // A legacy CLSID alone protects that slot against edits, but cannot
        // demonstrate that this input is usable by the Y360 desktop path.
        internal const string RawKey="{8943b373-388c-4395-b557-bc6dbaffafdb},2";
        static string PilotStatus(string id,Node props,Node fx,DriverIdentity driver) {
            if(fx.ContainsKey(CapturePlan.Disable)&&!fx.Has(CapturePlan.Disable,Field.Int(0)))
                return "EnhancementsDisabled";
            var expected=(string[])CapturePlan.fxSpec[CapturePlan.Modes].Data;
            if(!fx.TryGetValue(CapturePlan.Modes,out var modes)||modes.Kind!=RegistryValueKind.MultiString||
                !(modes.Data is string[] values)||values.Length!=expected.Length||
                !new HashSet<string>(values,StringComparer.OrdinalIgnoreCase).SetEquals(expected))
                return "IncompletePilotModes";
            if(driver==null || driver.Validate(id,props.Text(CapturePlan.Ks),false)!=null ||
                driver.BusProduct!="Star Y360" || !DriverIdentity.Same(driver.Service,"usbaudio") ||
                !driver.Hardware.Any(s=>DriverIdentity.Same(s,@"USB\VID_0D8C&PID_0012&REV_0100&MI_00")))
                return "PilotIdentityMismatch";
            // Only the known Windows serialized VT_BOOL TRUE is a positive
            // inventory signal. Live RAW capability is checked again by Rust.
            if(!props.TryGetValue(RawKey,out var raw)||raw.Kind!=RegistryValueKind.Binary||
                !(raw.Data is byte[] bytes)||!bytes.SequenceEqual(new byte[]{11,0,0,0,1,0,0,0,255,255,0,0}))
                return "PilotRawUnavailable";
            return "ProtectedStarPilot";
        }
        public static DevicePlan Inspect(IHive h,string id,DriverIdentity driver,string owner,string image,string pin) {
            var root=Root(id);
            var p=h.Read(root+@"\Properties");
            var fx=h.Read(root+@"\FxProperties");
            var ks=p?.Text(CapturePlan.Ks);
            bool bt=CapturePlan.HandsFree(ks,p?.Text(CapturePlan.Jack));
            bool headset=bt && DriverIdentity.Same(p.Text(CapturePlan.Jack),CapturePlan.HeadsetNode);
            var plan=new DevicePlan {Id=id, Name=p?.Text(CapturePlan.Product)??"麦克风",
                Bus=bt?"HFP":(new[]{"USB","HDAUDIO","INTELAUDIO","BTHLEDEVICE","ROOT"}.FirstOrDefault(
                    v=>ks!=null && ks.IndexOf(@"\\?\"+v+"#",StringComparison.OrdinalIgnoreCase)>=0)??"Other"),
                Driver=driver?.Service, Version=driver?.Version, HandsFree=bt, Strategy=headset?"CaptureEndpointOnly":CaptureLayout.Route(fx,bt)};
            DevicePlan Stop(string code) {plan.Reason=code;plan.State="Skipped";return plan;}
            bool isolated=headset && (DriverIdentity.Same(fx?.Text(CapturePlan.Effect),HeadsetSlot.Id) ||
                h.Read(HeadsetPlan.Binding(id))!=null);
            var result=isolated ? CapturePlan.Dedicated(h,id,owner,null,false,false)
                : CapturePlan.Evaluate(h,id,owner,image,null,false,false,false,true);
            if(result.Status=="Skipped") return Stop(result.Reason=="ProtectedStarPilot"
                ? PilotStatus(id,p,fx,driver) : result.Reason);
            if(driver==null) return Stop("DriverIdentityUnavailable");
            string mismatch=driver.Validate(id,ks,bt);
            if(mismatch!=null)return Stop(mismatch);
            bool wave=false;
            if(headset) {
                if(!HaloWave.SharedHeadsetUnmodified(h,id,ks))return Stop("NativeWaveConflict");
            } else if(bt) {
                try {
                    plan.Native=HaloWave.ResolveNative(h,id);
                    wave=plan.Native.Active(h);
                    if(wave && result.Status!="Bound")return Stop("UnownedWave");
                } catch(IOException) {return Stop("NativeWaveConflict");}
            }
            bool bound=result.Status=="Bound";
            plan.Fingerprint=Fingerprint(id,p,fx,driver,bound);
            var receipt=h.Read(Receipt(id));
            if(isolated) {
                // This registration has an independent image and recovery
                // path. The universal payload never authorizes its removal.
                if(!bound || receipt!=null || !HeadsetPlan.Intact(h,id,driver,plan.Fingerprint))
                    return Stop("ReceiptOrSettingsChanged");
                plan.State="Bound";plan.Strategy="RegisteredMfx";plan.Reason=result.Reason;
                return plan;
            }
            string build=bound?h.Read(CapturePlan.Bindings+"\\"+CapturePlan.GuidPart(id))?.Text("ImageSha256"):null;
            if(bound && !string.IsNullOrEmpty(pin) && !DriverIdentity.Same(build,pin))
                return Stop("DifferentImage");
            if(receipt!=null) {
                if(!bound || string.IsNullOrEmpty(build) || !receipt.Exact(ReceiptData(owner,build,plan.Fingerprint,wave)))
                    return Stop("ReceiptOrSettingsChanged");
                // An inventory-only checker has no trusted build pin. It can see a
                // valid binding, but cannot authorize removal or creation of one.
                plan.CanRemove=!string.IsNullOrEmpty(pin) && DriverIdentity.Same(build,pin);
            }
            if(!bound && !string.IsNullOrEmpty(pin)) {
                var checkedBuild=CapturePlan.Evaluate(h,id,owner,image,pin,false,false,false,true);
                if(checkedBuild.Status!="Candidate")return Stop(checkedBuild.Reason);
            }
            plan.State=result.Status;
            plan.Reason=headset && !bound ? "HeadsetCaptureOnly" : result.Reason;
            if(bound)plan.Strategy=wave?"NativeWaveMfx":"RegisteredMfx";
            return plan;
        }

        // No success is recorded until BOTH shared-mode clients return proof.
        // The caller re-reads the driver and session identity at each boundary.
        public static string Attach(IHive h,string id,string expected,string owner,string image,string pin,
            Func<DriverIdentity> driver,Func<bool> idle,Func<Proof> verify) {
            var before=Inspect(h,id,driver(),owner,image,pin);
            if(!before.Candidate||before.Fingerprint!=expected)return "Changed";
            for(int attempt=0;attempt<(before.Native!=null?2:1);attempt++) {
                if(!idle())return "Busy";
                var plan=Inspect(h,id,driver(),owner,image,pin);
                if(!plan.Candidate || plan.Fingerprint!=expected) return "Changed";
                bool wave=attempt==1;
                if(wave && plan.Native==null)return "Changed";
                Proof outcome;
                using(var edits=new TrialJournal(h)) {
                    edits.CheckAncestors(true);
                    if(edits.Read(Receipts)==null)edits.Create(Receipts,new Node());
                    if(CapturePlan.Evaluate(edits,id,owner,image,pin,false,true,false,true).Status!="Registered")
                        throw new IOException("CannotRegister");
                    if(wave) plan.Native.Install(edits);
                    if(!idle())return "Busy";
                    outcome=verify();
                    if(outcome==Proof.Passed) {
                        if(!idle())return "Busy";
                        var after=Inspect(edits,id,driver(),owner,image,pin);
                        if(after.State!="Bound" || after.Fingerprint!=expected || (after.Native?.Active(edits)??false)!=wave)
                            return "Changed";
                        edits.Create(Receipt(id),ReceiptData(owner,pin,expected,wave));
                        if(!Inspect(edits,id,driver(),owner,image,pin).CanRemove)throw new IOException("NoRecoveryRecord");
                        edits.Commit();
                        return wave?"VerifiedWave":"Verified";
                    }
                }
                // Never try another configuration on busy, privacy, identity,
                // clipping, timing, or leakage failures.
                if(outcome!=Proof.NoCallback || before.Native==null || wave) return outcome.ToString();
            }
            return "Failed";
        }
        public static string Detach(IHive h,string id,string expected,string owner,string image,string pin,
            Func<DriverIdentity> driver,Func<bool> idle) {
            if(!idle())return "Busy";
            using(var edits=new TrialJournal(h)) {
                var plan=Inspect(edits,id,driver(),owner,image,pin);
                if(!plan.CanRemove || plan.Fingerprint!=expected) return "Changed";
                bool wave=plan.Native?.Active(edits)??false;
                if(wave)plan.Native.Restore(edits);
                var result=CapturePlan.Evaluate(edits,id,owner,image,pin,true,true,false,true);
                if(result.Status!="Restored") throw new IOException("CannotRestore");
                edits.Remove(Receipt(id),ReceiptData(owner,pin,expected,wave),true);
                if(edits.Read(Receipts)?.Exact(new Node())==true)edits.Remove(Receipts,new Node(),true);
                var after=Inspect(edits,id,driver(),owner,image,pin);
                if(!after.Candidate || after.Fingerprint!=expected || !idle())return "Changed";
                edits.Commit();
                return "Restored";
            }
        }
    }

    // One duplex HFP endpoint per local trial. This path cannot construct a
    // writable Wave association, toggle an effect or replace a global DLL.
    public static class HeadsetPlan {
        const string RenderPrefix=@"SWD\MMDEVAPI\{0.0.0.00000000}.";
        const string Render=@"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\";
        static readonly string Universal=Path.Combine(Path.GetDirectoryName(HeadsetSlot.Image),"LiltCaptureUniversal.dll");
        public static string Binding(string id)=>HeadsetSlot.Bindings+"\\"+CapturePlan.GuidPart(id);
        static string Fx(string id)=>CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id)+@"\FxProperties";
        static Node Record(string stamp)=>new Node{
            ["Schema"]=Field.Int(1),["Baseline"]=Field.Text(stamp),Children=new[]{"Bindings"}};
        static bool Stock(Node n)=>n!=null && n.Count==2 &&
            DriverIdentity.Same(n.Text(CapturePlan.Efx),CapturePlan.MicrosoftProxy) &&
            DriverIdentity.Same(n.Text(CapturePlan.Category),CapturePlan.AnyNode);
        // Windows 11 can pre-create empty nested parameter stores even for
        // the inbox proxy. These are never registration slots or write targets.
        static bool EmptyContexts(IHive h,string path) {
            var fx=h.Read(path);
            if(fx==null || fx.Children.Length>16)return false;
            var names=new[]{"Default","User","Volatile"};
            foreach(string child in fx.Children) {
                if(!Guid.TryParseExact(child,"B",out var parsed) || parsed==Guid.Empty)return false;
                string context=path+"\\"+child;
                if(h.Read(context)?.Exact(new Node{Children=names})!=true ||
                    names.Any(n=>h.Read(context+"\\"+n)?.Exact(new Node())!=true))return false;
            }
            return true;
        }
        static bool Pair(IHive h,string id,DriverIdentity d) {
            var p=h.Read(CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id)+@"\Properties");
            string ks=p?.Text(CapturePlan.Ks);
            if(d==null || d.Validate(id,ks,true)!=null ||
               !DriverIdentity.Same(p?.Text(CapturePlan.Jack),CapturePlan.HeadsetNode) ||
               !HaloWave.SharedHeadsetUnmodified(h,id,ks))return false;
            var render=d.Children.Single(x=>x.StartsWith(RenderPrefix,StringComparison.OrdinalIgnoreCase));
            if(!Guid.TryParseExact(render.Substring(RenderPrefix.Length),"B",out var g)||g==Guid.Empty)return false;
            string path=Render+g.ToString("B");
            var other=h.Read(path+@"\Properties");
            return DriverIdentity.Same(other?.Text(CapturePlan.Ks),ks) &&
                DriverIdentity.Same(other?.Text(CapturePlan.Jack),CapturePlan.HeadsetNode) &&
                Stock(h.Read(path+@"\FxProperties")) && EmptyContexts(h,path+@"\FxProperties") && EmptyContexts(h,Fx(id));
        }
        internal static bool Intact(IHive h,string id,DriverIdentity d,string stamp) =>
            h.Read(HeadsetSlot.Root)?.Exact(Record(stamp))==true &&
            h.Read(HeadsetSlot.Bindings)?.Exact(new Node{Children=new[]{CapturePlan.GuidPart(id)}})==true &&
            h.Read(Fx(id))?.Count==4 && Pair(h,id,d);
        public static string Check(IHive h,string id,DriverIdentity d,string owner,string pin,bool bound) {
            var profile=Adaptive.Inspect(h,id,d,owner,Universal,null);
            if(!profile.HandsFree || profile.State!=(bound?"Bound":"Candidate") ||
                (!bound && profile.Reason!="HeadsetCaptureOnly") || !Pair(h,id,d))
                throw new IOException("Headset pair or capture profile changed: "+profile.Reason);
            if(h.Read(@"SOFTWARE\Lilt")==null || h.Read(Adaptive.Receipt(id))!=null ||
                (!bound && (h.Read(HeadsetSlot.Root)!=null || !Stock(h.Read(Fx(id))))))
                throw new IOException("Unexpected existing effects or registration.");
            var result=CapturePlan.Dedicated(h,id,owner,pin,false,false);
            if(result.Status!=profile.State || (bound && (!Intact(h,id,d,profile.Fingerprint) ||
                string.IsNullOrEmpty(pin) || h.Read(Binding(id))?.Text("ImageSha256")!=pin)))
                throw new IOException("Isolated profile rejected: "+result.Reason);
            return profile.Fingerprint;
        }
        public static void Change(TrialJournal h,string id,DriverIdentity d,string owner,string pin,string stamp,bool restore) {
            if(string.IsNullOrEmpty(stamp)||Check(h,id,d,owner,pin,restore)!=stamp)
                throw new IOException("Headset identity changed.");
            if(!restore) {
                h.Create(HeadsetSlot.Root,Record(stamp));
                h.Create(HeadsetSlot.Bindings,new Node());
            }
            if(CapturePlan.Dedicated(h,id,owner,pin,restore,true).Status!=(restore?"Restored":"Registered"))
                throw new IOException("Headset edit refused.");
            if(restore) {
                h.Remove(HeadsetSlot.Bindings,new Node(),true);
                var record=Record(stamp);record.Children=Array.Empty<string>();
                h.Remove(HeadsetSlot.Root,record,true);
            }
            if(Check(h,id,d,owner,pin,!restore)!=stamp)throw new IOException("Unexpected headset post-image.");
        }
        sealed class RebuiltView:IHive {
            readonly IHive source;
            readonly string path;
            public RebuiltView(IHive source,string path){this.source=source;this.path=path;}
            public Node Read(string key) {
                var current=source.Read(key);
                if(key!=path || !Stock(current))return current;
                var projected=new Node{Children=current.Children};
                foreach(var x in current)projected.Add(x.Key,x.Value);
                foreach(var x in HeadsetSlot.Fx)projected.Add(x.Key,x.Value);
                return projected;
            }
            public void Create(string key,Node fields)=>throw new NotSupportedException();
            public void SetNew(string key,Node fields)=>throw new NotSupportedException();
            public void Remove(string key,Node fields,bool delete)=>throw new NotSupportedException();
        }
        // Endpoint Builder may regenerate both derived values from the inbox
        // interface. Re-validate the entire registration before restoring only
        // the two absent fields. Partial stores, new IDs and changed drivers fail.
        public static bool RebindIfRebuilt(TrialJournal h,string id,DriverIdentity d,string owner,string pin,string stamp) {
            string path=Fx(id);
            bool reset=Stock(h.Read(path));
            if(reset) {
                if(string.IsNullOrEmpty(stamp)||Check(new RebuiltView(h,path),id,d,owner,pin,true)!=stamp)
                    throw new IOException("Rebuilt endpoint no longer matches.");
                h.SetNew(path,HeadsetSlot.Fx);
            }
            if(Check(h,id,d,owner,pin,true)!=stamp)throw new IOException("Changed input after refresh.");
            return reset;
        }
    }
}
