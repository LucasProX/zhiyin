using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using Microsoft.Win32;
namespace Lilt.Deployment {
    // No Win32 backend linked; failed transaction tests compare all nodes and values.
    public sealed class AdapterTests:IHive {
        const string Owner="S-1-5-21-1-2-3-1001";
        const string Image=@"C:\Program Files\Lilt\Audio\LiltCaptureUniversal.dll";
        static readonly string Pin=new string('A',64);
        const string Audio="{6994ad04-93ef-11d0-a3cc-00a0c9223196}";
        const string Mic="{DFF21BE1-F70F-11D0-B917-00A0C9223196}";
        const string Unique="{20000000-0000-4000-8000-000000000001}";
        const string Group="{40000000-0000-4000-8000-000000000003}";
        const string Vendor="{30000000-0000-4000-8000-000000000002}";
        const string Id=CapturePlan.Prefix+Unique, Device=CapturePlan.Capture+"\\"+Unique;
        const string Fx=Device+@"\FxProperties", Props=Device+@"\Properties";
        readonly Dictionary<string,Node> nodes=new Dictionary<string,Node>(StringComparer.OrdinalIgnoreCase);
        int writes,failAt,probes,failures;
        bool forbidSharedEdits;
        bool isolated;
        void GuardShared(string path) {
            if(isolated && !HeadsetSlot.MayWrite(Unique,path,false))
                throw new InvalidOperationException("Unrelated write in isolated trial");
            if(forbidSharedEdits && (path.StartsWith(@"SYSTEM\",StringComparison.OrdinalIgnoreCase) ||
                path.IndexOf(@"\Audio\Render\",StringComparison.OrdinalIgnoreCase)>=0))
                throw new InvalidOperationException("A shared headset must not write Wave or render properties");
        }
        static int checks;
        DriverIdentity driver;
        DevicePlan Inspect()=>Adaptive.Inspect(this,Id,driver,Owner,Image,Pin);
        static void Check(bool condition,string message) {checks++;if(!condition)throw new InvalidOperationException(message);}
        public Node Read(string path)=>nodes.TryGetValue(path,out var n)?n:null;
        void Link(string p,bool add) {
            int i=p.LastIndexOf('\\');
            if(i<0 || !nodes.TryGetValue(p.Substring(0,i),out var parent))return;
            string name=p.Substring(i+1);
            parent.Children=add?parent.Children.Append(name).ToArray():parent.Children.Where(x=>x!=name).ToArray();
        }
        void Fault(bool after) {
            if((++writes)==failAt){failures++;throw new IOException("interrupted");}
        }
        public void Create(string p,Node fields) {
            GuardShared(p);
            Fault(false);nodes.Add(p,new Node());Link(p,true);
            if(fields.Count!=0)SetNew(p,fields);
        }
        public void SetNew(string p,Node fields) {
            GuardShared(p);
            foreach(var kv in fields){Fault(false);nodes[p].Add(kv.Key,kv.Value);Fault(true);}
        }
        public void Remove(string p,Node fields,bool delete) {
            GuardShared(p);
            var current=nodes[p];
            if(delete && !current.Exact(fields))throw new IOException("not ours");
            foreach(var kv in fields) {
                if(!current.Has(kv.Key,kv.Value))throw new IOException("changed");
                Fault(false);current.Remove(kv.Key);Fault(true);
            }
            if(delete){Fault(false);nodes.Remove(p);Link(p,false);}
        }
        AdapterTests(string bus,bool roots=false) {
            var bt=bus=="BTHHFENUM";
            string instance=bt?@"BthHFPAudio\7&1234abcd&0&01":@"vid_1234&pid_5678\fixture";
            string media=bus+"\\"+instance;
            string ks=@"{2}.\\?\"+media.Replace('\\','#')+"#"+Audio+(bt?@"\wave":@"\global");
            var jack=bt?CapturePlan.HfpNode:Mic;
            nodes[Device]=new Node{["DeviceState"]=Field.Int(1)};
            nodes[Props]=new Node{[CapturePlan.Ks]=Field.Text(ks),[CapturePlan.Product]=Field.Text("Unseen Test Device"),[CapturePlan.Jack]=Field.Text(jack)};
            nodes[Fx]=new Node{[CapturePlan.Category]=Field.Text(bt?CapturePlan.AnyNode:jack)};
            if(roots) {
                nodes[@"SOFTWARE\Lilt"]=new Node{Children=new[]{"Capture"}};
                nodes[@"SOFTWARE\Lilt\Capture"]=new Node{Children=new[]{"Bindings"}};
                nodes[CapturePlan.Bindings]=new Node();
            }
            if(bt) {
                nodes[Fx][CapturePlan.Efx]=Field.Text(CapturePlan.MicrosoftProxy);
                var path=@"SYSTEM\CurrentControlSet\Control\DeviceClasses\"+Audio+@"\##?#"+media.Replace('\\','#')+"#"+Audio+@"\#Wave\Device Parameters\MSFX\0";
                nodes[path]=new Node{[CapturePlan.Category]=Field.Text(CapturePlan.AnyNode),[CapturePlan.Efx]=Field.Text(CapturePlan.MicrosoftProxy)};
            }
            driver=new DriverIdentity{Parent=media,Container=Group,CaptureContainer=Group,Healthy=true,MatchedRender=true,
                Hardware=new[]{bt?@"BTHHFENUM\BthHFPAudio":@"USB\VID_1234&PID_5678"},Children=new[]{@"SWD\MMDEVAPI\"+Id,@"SWD\MMDEVAPI\{0.0.0.00000000}."+Group},
                Service=bt?"BthHFAud":"usbaudio",Version="10.0.1",Inf=bt?"microsoft_bluetooth_hfp.inf":"wdma_usb.inf"};
        }
        Dictionary<string,Node> Snapshot() {
            return nodes.ToDictionary(k=>k.Key,k=>{
                var n=new Node{Children=k.Value.Children.ToArray()};
                foreach(var v in k.Value)n.Add(v.Key,v.Value);
                return n;
            },StringComparer.OrdinalIgnoreCase);
        }
        bool Same(Dictionary<string,Node> copy)=>nodes.Count==copy.Count&&copy.All(pair=>Read(pair.Key)?.Exact(pair.Value)==true);
        string Attach(Proof proof,bool fallback=false,Func<bool> idle=null) {
            var stamp=Inspect().Fingerprint;
            return Adaptive.Attach(this,Id,stamp,Owner,Image,Pin,()=>driver,idle??(()=>true),()=>{
                probes++;
                if(fallback && probes==1)return Proof.NoCallback;
                return proof;
            });
        }
        string Restore()=>Adaptive.Detach(this,Id,Inspect().Fingerprint,Owner,Image,Pin,()=>driver,()=>true);
        static Field List(params string[] values)=>new Field(RegistryValueKind.MultiString,values);
        static AdapterTests Headset(bool roots=false) {
            var test=new AdapterTests("BTHHFENUM",roots);
            test.Read(Props)[CapturePlan.Jack]=Field.Text(CapturePlan.HeadsetNode);
            test.Read(Props)[CapturePlan.Product]=Field.Text("Previously unseen Bluetooth device");
            // Mirror the observed duplex layout without copying machine identifiers.
            string render=CapturePlan.Capture.Substring(0,CapturePlan.Capture.LastIndexOf('\\'))+@"\Render\"+Group;
            test.nodes[render+@"\Properties"]=new Node{
                [CapturePlan.Ks]=test.Read(Props)[CapturePlan.Ks],
                [CapturePlan.Jack]=Field.Text(CapturePlan.HeadsetNode)};
            test.nodes[render+@"\FxProperties"]=new Node{
                [CapturePlan.Efx]=Field.Text(CapturePlan.MicrosoftProxy),
                [CapturePlan.Category]=Field.Text(CapturePlan.AnyNode)};
            test.forbidSharedEdits=true;
            return test;
        }
        static int Interrupt(bool bt,bool restore,bool shared=false) {
            int total=0;
            for(int index=1;index<420;index++) {
                var test=shared?Headset(restore):new AdapterTests(bt?"BTHHFENUM":"USB",restore);
                if(restore)test.Attach(Proof.Passed,bt && !shared);
                var saved=test.Snapshot();
                test.writes=0;test.failAt=index;
                try {
                    string outcome=restore?test.Restore():test.Attach(Proof.Passed,bt && !shared);
                    if(test.failures==0) {
                        Check(outcome==(restore?"Restored":(bt && !shared?"VerifiedWave":"Verified")),"unexpected final state "+outcome);
                        return total;
                    }
                    if(!test.Same(saved) && outcome=="VerifiedWave") {
                        // A transient fault during the first rollback may now be recovered.
                        Check(test.Inspect().CanRemove && test.Restore()=="Restored","retry lost receipt");
                        total++;continue;
                    }
                    throw new Exception("unexpected recovery result "+outcome);
                } catch(Exception e) when(test.failures==1) {
                    Check(test.Same(saved),"interruption "+index+" bt="+bt+" restore="+restore+" "+e.Message);
                    total++;
                }
            }
            throw new Exception("fault loop did not end");
        }
        static AdapterTests Isolated() {
            var t=Headset(true);
            // Existing older universal COM DLL and a sibling capture binding.
            var sibling=Device.Replace(Unique,Vendor);
            t.nodes[sibling]=new Node{["DeviceState"]=Field.Int(1)};
            var wired=new AdapterTests("USB");
            t.nodes[sibling+@"\Properties"]=wired.Read(Props);
            t.nodes[sibling+@"\FxProperties"]=wired.Read(Fx);
            if(CapturePlan.Evaluate(t,CapturePlan.Prefix+Vendor,Owner,Image,new string('F',64),false,true).Status!="Registered")
                throw new Exception("sibling setup");
            // Empty Windows 11 parameter stores are preserved verbatim.
            var context=Fx+"\\"+Group;
            t.nodes[Fx].Children=new[]{Group};
            t.nodes[context]=new Node{Children=new[]{"Default","Volatile","User"}};
            foreach(var s in t.nodes[context].Children)t.nodes[context+"\\"+s]=new Node();
            t.isolated=true;t.writes=0;
            return t;
        }
        string TrialStamp(bool bound)=>HeadsetPlan.Check(this,Id,driver,Owner,Pin,bound);
        void IsolatedChange(bool remove,bool keep=true) {
            string expected=TrialStamp(remove);
            using(var log=new TrialJournal(this)){
                HeadsetPlan.Change(log,Id,driver,Owner,Pin,expected,remove);
                if(keep)log.Commit();
            }
        }
        static int CheckIsolated() {
            var t=Isolated();var prior=t.Snapshot();
            string stamp=t.TrialStamp(false);
            Check(t.Inspect().Reason=="DifferentImage","shared image pin still enforced");
            t.IsolatedChange(false,false);
            Check(t.Same(prior),"unverified trial rollback");
            t.IsolatedChange(false);
            Check(t.TrialStamp(true)==stamp && t.Inspect().State=="Bound" && !t.Inspect().CanRemove &&
                t.Read(Fx).Text(CapturePlan.Effect)==HeadsetSlot.Id,"independent headset owned");
            Check(Adaptive.Detach(t,Id,stamp,Owner,Image,Pin,()=>t.driver,()=>true)=="Changed","universal cannot remove headset");
            t.IsolatedChange(true);
            Check(t.Same(prior),"headset restoration preserves other registration");
            foreach(string reason in new[]{"rebuild","partial","driver","image","owner","identity"}) {
                var reset=Isolated();
                string expected=reset.TrialStamp(false);
                var original=reset.Snapshot();
                using(var journal=new TrialJournal(reset)) {
                    HeadsetPlan.Change(journal,Id,reset.driver,Owner,Pin,expected,false);
                    Check(!HeadsetPlan.RebindIfRebuilt(journal,Id,reset.driver,Owner,Pin,expected),"live fields must not be rewritten");
                    reset.Read(Fx).Remove(CapturePlan.Effect);
                    if(reason!="partial")reset.Read(Fx).Remove(CapturePlan.Modes);
                    int beforeWrites=reset.writes;
                    if(reason=="driver")reset.driver.Version="2.0.0";
                    bool allowed=false;
                    try{
                        allowed=HeadsetPlan.RebindIfRebuilt(journal,Id,reset.driver,reason=="owner"?Owner+"2":Owner,
                            reason=="image"?new string('1',64):Pin,reason=="identity"?new string('B',64):expected);
                    }catch(IOException){}
                    Check(allowed==(reason=="rebuild") && (allowed || reset.writes==beforeWrites),"rebuild guard "+reason);
                }
                Check(reset.Same(original),"rebuild rollback "+reason);
            }
            foreach(var scenario in new[]{"identity","render","context","driver","other","registration","proxy"}) {
                var bad=Isolated();
                if(scenario=="identity")bad.Read(Props)[CapturePlan.Jack]=Field.Text(CapturePlan.HfpNode);
                if(scenario=="render")bad.nodes.First(k=>k.Key.Contains(@"\Render\")&&k.Key.EndsWith(@"\Properties")).Value[CapturePlan.Ks]=Field.Text("");
                if(scenario=="context")bad.Read(Fx+"\\"+Group+@"\User")["External"]=Field.Int(1);
                if(scenario=="driver")bad.driver.MatchedRender=false;
                if(scenario=="other")bad.nodes[HeadsetSlot.Root]=new Node();
                if(scenario=="registration")bad.nodes[HeadsetSlot.Com]=new Node();
                if(scenario=="proxy")bad.Read(Fx)[CapturePlan.Efx]=Field.Text(Vendor);
                bool blocked=false;
                try{bad.IsolatedChange(false);}catch(IOException){blocked=true;}
                Check(blocked&&bad.writes==0,"must reject "+scenario);
            }
            foreach(string path in new[]{CapturePlan.Bindings,CapturePlan.Com,CapturePlan.Apo,Device,Device+@"\Properties",
                Fx.Replace(Unique,Vendor),Fx.Replace(@"\Capture\",@"\Render\"),Fx+@"\Other",HeadsetSlot.Bindings+"\\"+Vendor})
                Check(!HeadsetSlot.MayWrite(Unique,path,false),"headset write scope");
            Check(!HeadsetSlot.MayWrite(Unique,Fx,true),"must not create endpoint or FX store");
            int total=0;
            foreach(bool remove in new[]{false,true}) {
                for(int index=1;index<300;index++) {
                    var next=Isolated();
                    if(remove)next.IsolatedChange(false);
                    var snapshot=next.Snapshot();
                    next.writes=0;next.failAt=index;
                    try{next.IsolatedChange(remove);if(next.failures==0)break;throw new Exception("interruption did not propagate");}
                    catch(IOException) when(next.failures==1){Check(next.Same(snapshot),"isolated fault "+index);total++;}
                    if(index==299)throw new Exception("isolated fault loop did not end");
                }
            }
            return total;
        }
        public static string Run() {
            checks=0;
            foreach(var bus in new[]{"USB","HDAUDIO","INTELAUDIO","BTHHFENUM"}) {
                bool bt=bus=="BTHHFENUM";
                var test=new AdapterTests(bus,true);
                var plan=test.Inspect();
                Check(plan.Candidate && !plan.GraphVerified && test.writes==0 && !plan.CanRemove, bus+" preflight "+plan.Reason);
                var before=test.Snapshot();
                Check(test.Attach(Proof.Passed,bt)==(bt?"VerifiedWave":"Verified"),"successful proof "+bus);
                Check(test.Inspect().CanRemove&&!test.Inspect().GraphVerified,"receipt must not imply current audio");
                var readonlyPlan=Adaptive.Inspect(test,Id,test.driver,Owner,Image,"");
                Check(readonlyPlan.State=="Bound"&&!readonlyPlan.CanRemove,"untrusted reader must not authorize removal");
                var different=Adaptive.Inspect(test,Id,test.driver,Owner,Image,new string('E',64));
                Check(different.Reason=="DifferentImage"&&!different.CanRemove&&!different.Candidate,"different build must not edit");
                Check(test.Restore()=="Restored" && test.Same(before),"round trip "+bus);
                foreach(var proof in new[]{Proof.Failed,Proof.Cancelled,Proof.Busy,Proof.NoCallback}) {
                    var fail=new AdapterTests(bus);
                    var saved=fail.Snapshot();
                    Check(fail.Attach(proof)==proof.ToString() && fail.Same(saved),"rollback on "+proof);
                    Check(fail.probes==(bt&&proof==Proof.NoCallback?2:1),"unsafe fallback "+proof);
                }
                var busy=new AdapterTests(bus);
                Check(busy.Attach(Proof.Passed,false,()=>false)=="Busy"&&busy.writes==0,"busy");
                var revoked=new AdapterTests(bus);
                int calls=0; var old=revoked.Snapshot();
                Check(revoked.Attach(Proof.Passed,false,()=>++calls<3)=="Busy"&&revoked.Same(old),"session raced proof");
            }
            // A successful detach preserves the shared Lilt parent keys.
            var headset=Headset(true);
            var start=headset.Snapshot();
            var headsetPlan=headset.Inspect();
            Check(headsetPlan.Candidate && headsetPlan.HandsFree && headsetPlan.Bus=="HFP" && headsetPlan.Native==null &&
                headsetPlan.Reason=="HeadsetCaptureOnly" && headsetPlan.Strategy=="CaptureEndpointOnly" &&
                !headsetPlan.GraphVerified && headset.writes==0,"headset inventory must not claim verification");
            bool rejected=false;
            try{HaloWave.ResolveNative(headset,Id);}catch(IOException){rejected=true;}
            Check(rejected,"shared headset has no writable Wave association");
            Check(CapturePlan.Evaluate(headset,Id,Owner,Image,Pin,false,true).Status=="Skipped" &&
                headset.writes==0,"old setup must not accept a shared pin");
            Check(headset.Attach(Proof.Passed)=="Verified" && headset.probes==1,"one capture-only attempt");
            Check(headset.Inspect().CanRemove && headset.Inspect().Native==null &&
                headset.Read(Fx).Has(CapturePlan.Category,Field.Text(CapturePlan.AnyNode)),"headset keeps the original proxy");
            Check(headset.Restore()=="Restored" && headset.Same(start),"headset round trip");
            foreach(var proof in new[]{Proof.NoCallback,Proof.Failed,Proof.Cancelled,Proof.Busy}) {
                var failed=Headset();
                var original=failed.Snapshot();
                Check(failed.Attach(proof)==proof.ToString() && failed.probes==1 && failed.Same(original),
                    "never fall back to Wave for a headset "+proof);
            }
            var conflict=Headset();
            conflict.nodes[HaloWave.ResolveNative(new AdapterTests("BTHHFENUM"),Id).Root]=new Node();
            Check(conflict.Inspect().Reason=="NativeWaveConflict"&&conflict.Attach(Proof.Passed)=="Changed"&&conflict.writes==0,
                "foreign headset Wave remains untouched");
            var pairMissing=Headset();pairMissing.driver.MatchedRender=false;
            Check(pairMissing.Inspect().Reason=="UnverifiedHfpPair"&&pairMissing.writes==0,"missing paired render");
            var mismatched=Headset();mismatched.Read(Fx)[CapturePlan.Category]=Field.Text(CapturePlan.HfpNode);
            Check(mismatched.Inspect().Reason=="HandsFreeProxyMismatch"&&mismatched.writes==0,"wrong proxy association");
            foreach(var slot in new[]{5,7,13,15}) {
                var test=new AdapterTests("USB",true);
                var fx=test.Read(Fx);
                fx.Add(CaptureLayout.Fx+slot,slot<10?Field.Text(Vendor):List(Vendor,Group));
                fx.Add(CaptureLayout.Processing+(slot<10?slot:slot-8),List(Unique));
                var saved=test.Snapshot();
                Check(test.Inspect().Strategy=="PreserveAdjacentEffects"&&test.Attach(Proof.Passed)=="Verified","coexistence "+slot);
                Check(test.Restore()=="Restored" && test.Same(saved),"preserve all vendor fields");
            }
            void Block(Action<AdapterTests> alter,string expected,string bus="USB") {
                var f=new AdapterTests(bus);alter(f);
                var r=f.Inspect();
                Check(!r.Candidate && r.Reason==expected && f.Attach(Proof.Passed)=="Changed" && f.writes==0,expected+" got "+r.Reason);
            }
            Block(f=>f.Read(Props)[CaptureLayout.Selected]=Field.Text(Vendor),"AlternateEffectSet");
            Block(f=>f.Read(Props)[CaptureLayout.Current]=new Field(RegistryValueKind.Binary,new byte[36]),"AlternateEffectSet");
            Block(f=>f.Read(Fx)[CaptureLayout.Fx+13]=List(Vendor,Vendor),"MalformedAdjacentEffect");
            Block(f=>f.Read(Fx)[CaptureLayout.Fx+5]=Field.Text(CapturePlan.Id),"MalformedAdjacentEffect");
            Block(f=>f.Read(Fx)[CaptureLayout.Processing+7]=List(Vendor),"MalformedAdjacentModes");
            Block(f=>{f.Read(Fx)[CaptureLayout.Fx+5]=Field.Text(Vendor);f.Read(Fx)[CaptureLayout.Fx+13]=List(Vendor);},"ConflictingAdjacentEffects");
            foreach(int i in new[]{1,2})Block(f=>f.Read(Fx)[CaptureLayout.Fx+i]=Field.Text(Vendor),"LegacyAudioEffects");
            Block(f=>f.Read(Fx)[CaptureLayout.Fx+14]=List(Vendor),"CompositeModeInUse");
            Block(f=>f.Read(Fx)[CapturePlan.Effect]=Field.Text(Vendor),"ModeInUse");
            Block(f=>f.Read(Fx)[CapturePlan.Disable]=Field.Int(1),"EnhancementsDisabled");
            Block(f=>f.Read(Fx)[Vendor+",100"]=Field.Text(Vendor),"ExistingEffectPackOrComponent");
            Block(f=>f.Read(Fx)["other"]=Field.Text(Vendor),"ExistingOrUnknownEffects");
            Block(f=>f.driver.Parent=@"USB\fake\input","DriverIdentityChanged");
            Block(f=>f.driver.CaptureContainer=Vendor,"ContainerMismatch");
            Block(f=>f.driver.MatchedRender=false,"UnverifiedHfpPair","BTHHFENUM");
            Block(f=>f.driver.Inf="other.inf","UnverifiedHfpPair","BTHHFENUM");
            Block(f=>f.driver.Service="OEM","UnverifiedHfpPair","BTHHFENUM");
            Block(f=>f.nodes[HaloWave.ResolveNative(f,Id).Root]=new Node(),"NativeWaveConflict","BTHHFENUM");
            Block(f=>f.Read(HaloWave.ResolveNative(f,Id).Native)[CapturePlan.Efx]=Field.Text(Vendor),"NativeWaveConflict","BTHHFENUM");
            foreach(string bus in new[]{"ROOT","SWD","BTHLEDEVICE"})Block(f=>{},"UnsupportedBusOrJack",bus);
            // The dedicated slot is always protected. Disabled, foreign and
            // partial installations must never inflate the linked count.
            void Pilot(Action<AdapterTests> change,string reason) {
                var f=new AdapterTests("USB");
                f.nodes[CapturePlan.Capture]=new Node{Children=new[]{Unique}};
                f.driver.BusProduct="Star Y360";
                f.driver.Hardware=new[]{@"USB\VID_0D8C&PID_0012&REV_0100&MI_00"};
                f.Read(Props)[Adaptive.RawKey]=new Field(RegistryValueKind.Binary,new byte[]{11,0,0,0,1,0,0,0,255,255,0,0});
                f.Read(Fx)[CapturePlan.Effect]=Field.Text("{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}");
                f.Read(Fx)[CapturePlan.Modes]=CapturePlan.fxSpec[CapturePlan.Modes];
                change(f);
                var row=InventoryReader.Scan(f,Owner,Image,"",id=>f.driver).Single();
                Check(row.Reason==reason && row.State==(reason=="ProtectedStarPilot"?"Pilot":"Skipped") &&
                    !row.Candidate && !row.CanRemove && !row.GraphVerified && f.Attach(Proof.Passed)=="Changed" &&
                    f.writes==0,"pilot disposition "+reason+" got "+row.Reason);
            }
            Pilot(f=>{},"ProtectedStarPilot");
            Pilot(f=>f.Read(Fx)[CapturePlan.Disable]=Field.Int(1),"EnhancementsDisabled");
            Pilot(f=>f.Read(Fx)[CapturePlan.Disable]=Field.Text("0"),"EnhancementsDisabled");
            Pilot(f=>f.Read(Fx).Remove(CapturePlan.Modes),"IncompletePilotModes");
            Pilot(f=>f.Read(Fx)[CapturePlan.Modes]=List(Vendor,Vendor,Vendor,Vendor),"IncompletePilotModes");
            Pilot(f=>f.driver.BusProduct="Other","PilotIdentityMismatch");
            Pilot(f=>f.driver.Hardware=new[]{@"USB\VID_0D8C&PID_0012"},"PilotIdentityMismatch");
            Pilot(f=>f.driver.Service="other","PilotIdentityMismatch");
            Pilot(f=>f.driver.Healthy=false,"PilotIdentityMismatch");
            Pilot(f=>f.Read(Props).Remove(Adaptive.RawKey),"PilotRawUnavailable");
            Pilot(f=>f.Read(Props)[Adaptive.RawKey]=new Field(RegistryValueKind.Binary,new byte[12]),"PilotRawUnavailable");
            var fixture=new AdapterTests("USB");
            var first=fixture.Inspect();
            string stamp=InventoryReader.Stamp(new[]{first},Owner,Pin);
            Check(stamp.Length==64&&stamp==InventoryReader.Stamp(new[]{fixture.Inspect()},Owner,Pin),"stable authorization scope");
            Check(stamp!=InventoryReader.Stamp(new DevicePlan[0],Owner,Pin),"empty inventory is distinct");
            Check(stamp!=InventoryReader.Stamp(new[]{first},Owner+"0",Pin),"another account must not reuse approval");
            Check(stamp!=InventoryReader.Stamp(new[]{first},Owner,new string('D',64)),"a different component requires a new plan");
            fixture.driver.Version="changed";
            Check(stamp!=InventoryReader.Stamp(new[]{fixture.Inspect()},Owner,Pin),"a driver update invalidates the plan");
            var race=new AdapterTests("USB");
            string signature=race.Inspect().Fingerprint;
            race.driver.Version="updated";
            Check(Adaptive.Attach(race,Id,signature,Owner,Image,Pin,()=>race.driver,()=>true,()=>Proof.Passed)=="Changed"&&race.writes==0,"driver race");
            var foreign=new AdapterTests("USB"); foreign.Attach(Proof.Passed);
            foreign.Read(Fx)[CapturePlan.Efx]=Field.Text(Vendor);
            var changed=foreign.Snapshot();
            Check(foreign.Restore()=="Changed" && foreign.Same(changed),"restore must not undo driver update");
            // A foreign process can recreate a parent between delete and compensation.
            // Neither the old values nor a missing child may be added to the new tree.
            var hijack=new AdapterTests("USB");
            string root=@"Test\Recreated", nested=root+@"\Child";
            var oldParent=new Node{["Original"]=Field.Int(1)};
            var oldChild=new Node{["Config"]=Field.Int(2)};
            hijack.Create(root,oldParent);hijack.Create(nested,oldChild);
            var recovery=new TrialJournal(hijack);
            recovery.Remove(nested,oldChild,true);
            recovery.Remove(root,oldParent,true);
            var otherParent=new Node{["External"]=Field.Int(1)};
            hijack.Create(root,otherParent);
            var raced=hijack.Snapshot();
            bool reported=false;
            try {recovery.Dispose();} catch(AggregateException){reported=true;}
            Check(reported && hijack.Same(raced) && hijack.Read(nested)==null,"foreign parent must remain untouched");
            int interruptions=Interrupt(false,false)+Interrupt(false,true)+Interrupt(true,false)+Interrupt(true,true)
                +Interrupt(true,false,true)+Interrupt(true,true,true)+CheckIsolated();
            return "PASS adaptive device policy: "+checks+" assertions, "+interruptions+" simulated interruptions (all verified or restored).";
        }
    }
}
