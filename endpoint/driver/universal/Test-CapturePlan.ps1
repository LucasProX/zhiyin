#Requires -Version 7.0
# No Windows registry backend is loaded. The same install/restore code operates
# against an isolated dictionary. A thrown operation discards the whole candidate.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ('Lilt.Deployment.CapturePlan' -as [type]) { throw 'Run this test in a fresh pwsh process.' }
$policy = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'CapturePlan.cs') -Raw -Encoding UTF8
$tests = @'
namespace Lilt.Deployment {
    public sealed class Fixture : IHive {
        readonly Dictionary<string, Node> keys = new Dictionary<string, Node>(StringComparer.OrdinalIgnoreCase);
        int writes, failAfter;
        void Link(string path, bool add) {
            if (!path.StartsWith(@"SOFTWARE\Lilt\", StringComparison.OrdinalIgnoreCase)) return;
            int split = path.LastIndexOf('\\');
            if (!keys.TryGetValue(path.Substring(0,split), out var parent)) return;
            string child = path.Substring(split+1);
            parent.Children = add ? parent.Children.Append(child).Distinct().ToArray()
                                  : parent.Children.Where(x => x != child).ToArray();
        }
        public Node Read(string path) => keys.TryGetValue(path, out var n) ? n : null;
        void Checkpoint() {
            writes++;
            if (writes == failAfter) throw new InvalidOperationException("simulated interruption");
        }
        public void Create(string path, Node fields) {
            keys.Add(path, new Node());
            Link(path,true);
            if (path == CapturePlan.Inproc) keys[CapturePlan.Com].Children=new[]{"InProcServer32"};
            if (path.EndsWith(@"\Device Parameters\FX\0")) keys[path.Substring(0,path.Length-2)].Children=new[]{"0"};
            SetNew(path, fields);
        }
        public void SetNew(string path, Node fields) {
            var n = keys[path];
            foreach (var field in fields) {
                n.Add(field.Key, field.Value);
                Checkpoint();
            }
        }
        public void Remove(string path, Node fields, bool deleteKey) {
            var n = keys[path];
            if (deleteKey && !n.Exact(fields)) throw new Exception("foreign data");
            foreach (var field in fields) {
                if (!n.Has(field.Key, field.Value)) throw new Exception("data mismatch");
                n.Remove(field.Key);
                Checkpoint();
            }
            if (deleteKey) { keys.Remove(path); Link(path,false); }
            if (deleteKey && path.EndsWith(@"\Device Parameters\FX\0")) keys[path.Substring(0,path.Length-2)].Children=Array.Empty<string>();
            if (deleteKey && path == CapturePlan.Inproc)
                keys[CapturePlan.Com].Children = Array.Empty<string>();
        }
        static void Assert(bool value, string message) { if (!value) throw new Exception(message); }
        const string One = "{12345678-1234-5678-1234-567812345678}";
        const string Two = "{a02e1242-d9f5-4d31-ab58-945bffbd4f60}";
        const string Jack = "{DFF21BE1-F70F-11D0-B917-00A0C9223196}";
        const string Owner = "S-1-5-21-1-2-3-1001";
        const string Image = @"C:\Program Files\Lilt\Audio\LiltCaptureUniversal.dll";
        static readonly string Hash = new string('A', 64);
        static string Device(string guid) => CapturePlan.Capture + "\\" + guid;
        static string Fx(string guid) => Device(guid) + @"\FxProperties";
        static string Props(string guid) => Device(guid) + @"\Properties";
        static string Binding(string guid) => CapturePlan.Bindings + "\\" + guid;
        void AddMic(string id, string bus) {
            keys.Add(Device(id), new Node { ["DeviceState"] = Field.Int(1) });
            keys.Add(Props(id), new Node {
                [CapturePlan.Ks] = Field.Text(@"{2}.\\?\" + bus + @"#vid_1234&pid_5678#instance#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\global"),
                [CapturePlan.Jack] = Field.Text(Jack)
            });
            keys.Add(Fx(id), new Node {
                [CapturePlan.Disable] = Field.Int(0), [CapturePlan.Category] = Field.Text(Jack),
                Children = new[] { "DefaultSettings" }
            });
        }
        Fixture Fresh() {
            var f = new Fixture();
            foreach (var pair in keys) {
                var copy = new Node { Children = pair.Value.Children };
                foreach (var kv in pair.Value) copy.Add(kv.Key, kv.Value);
                f.keys.Add(pair.Key, copy);
            }
            return f;
        }
        bool Same(Fixture other) => keys.Count == other.keys.Count && keys.All(x =>
            other.keys.TryGetValue(x.Key, out Node value) && x.Value.Exact(value));
        Report Run(string id, bool restore = false, bool apply = false, string owner = Owner, string pin = null) {
            // Derive subkey lists the way the real registry does.
            keys[CapturePlan.Bindings].Children = new[] { One, Two }.Where(x => keys.ContainsKey(Binding(x))).ToArray();
            var com = Read(CapturePlan.Com);
            if (com != null) com.Children = Read(CapturePlan.Inproc) == null ? Array.Empty<string>() : new[] { "InProcServer32" };
            return CapturePlan.Evaluate(this, CapturePlan.Prefix + id, owner, Image, pin ?? (apply ? Hash : null), restore, apply);
        }

        // Simulate the API's atomic commit rule. Only a finished candidate can replace the original hive.
        static int FailureCases(Fixture input, bool restore) {
            for (int i = 1; i < 100; ++i) {
                var candidate = input.Fresh();
                candidate.failAfter = i;
                try {
                    var report = candidate.Run(One, restore, true);
                    Assert(report.Status == (restore ? "Restored" : "Registered"), "failure test skipped");
                    return i - 1;
                } catch (InvalidOperationException e) when (e.Message == "simulated interruption") {
                    Assert(input.Run(One, restore).Status == (restore ? "WouldRestore" : "Candidate"), "failed transaction leaked a change");
                }
            }
            throw new Exception("fault loop never completed");
        }

        static int TestJournal(Fixture input, bool restore) {
            var baseline=input.Fresh();
            baseline.Run(One,restore);
            for(int i=1;i<=100;i++){
                var test=baseline.Fresh();
                test.failAfter=i;
                bool reachedEnd=false;
                try {
                    using(var journal=new TrialJournal(test)) {
                        var r=CapturePlan.Evaluate(journal,CapturePlan.Prefix+One,Owner,Image,Hash,restore,true);
                        Assert(r.Status==(restore?"Restored":"Registered"),"journal operation was skipped");
                        reachedEnd=true;
                        test.failAfter=0;
                        // Dispose without Commit must also undo a complete trial.
                    }
                }catch(InvalidOperationException e) when(e.Message=="simulated interruption") {}
                test.Run(One,restore);
                Assert(test.Same(baseline),"journal recovery failed after field "+i);
                if (reachedEnd) return i-1;
            }
            throw new Exception("journal interruption loop never ended");
        }
        // The host uses two separately scoped journals. A failure while
        // detaching the endpoint must also put the Wave association back.
        static int TestCombinedRestore(Fixture input, HaloWave target) {
            const string top = @"SOFTWARE\Lilt";
            const string capture = top + @"\Capture";
            var native = input.Fresh();
            native.keys.Remove(CapturePlan.Bindings);
            var ready = native.Fresh();
            ready.Create(top,new Node());
            ready.Create(capture,new Node());
            ready.Create(CapturePlan.Bindings,new Node());
            Assert(ready.Run(One,false,true).Status == "Registered","restore fixture registration");
            target.Install(ready);
            string Status(Fixture f, string pin = null, string owner = Owner) =>
                HaloRestore.Inspect(f,target,owner,Image,pin ?? Hash);
            Assert(Status(ready) == "Installed" && Status(native) == "Detached","read-only recovery states");
            void Reject(Fixture f, string pin = null, string owner = Owner) {
                var before=f.Fresh();
                try { Status(f,pin,owner); throw new Exception("Unverified restore accepted"); }
                catch(IOException) {}
                Assert(f.Same(before),"preflight wrote data");
            }
            Reject(ready,new string('F',64));
            Reject(ready,null,"S-1-5-21-1-2-3-1002");
            var drift=ready.Fresh();
            drift.Read(target.Native)[CapturePlan.Efx]=Field.Text("other");
            Reject(drift);
            drift=ready.Fresh();
            drift.Read(top)["Foreign"]=Field.Int(1);
            Reject(drift);
            drift=ready.Fresh();
            Assert(drift.Run(Two,false,true).Status=="Registered","sibling fixture");
            Reject(drift);
            drift=ready.Fresh();
            target.Restore(drift);
            Reject(drift);
            drift=ready.Fresh();
            drift.Read(CapturePlan.Inproc)["ThreadingModel"]=Field.Text("Other");
            Reject(drift);
            drift=ready.Fresh();
            drift.Read(Fx(One))[CapturePlan.Category]=Field.Text(CapturePlan.HfpNode);
            Reject(drift);
            for(int i=1; i<=100; i++) {
                var f=ready.Fresh();
                f.failAfter=i;
                try {
                    using(var wave=new TrialJournal(f))
                    using(var endpoint=new TrialJournal(f))
                        HaloRestore.Detach(wave,endpoint,target,Owner,Image,Hash);
                    Assert(f.Same(native) && Status(f)=="Detached","native state after joint restore");
                    return i-1;
                } catch(InvalidOperationException e) when(e.Message=="simulated interruption") {
                    Assert(f.Same(ready) && Status(f)=="Installed","joint restore leaked an edit at "+i);
                }
            }
            throw new Exception("joint restore interruption loop never ended");
        }
        static int TestWave(Fixture input) {
            var bt=input.Fresh();
            bt.Read(Props(One))[CapturePlan.Product]=Field.Text("花再 Halo Soundbar Hands-Free");
            const string ms=@"SYSTEM\CurrentControlSet\Control\DeviceClasses\{6994ad04-93ef-11d0-a3cc-00a0c9223196}\##?#BTHHFENUM#BthHFPAudio#7&1234abcd&0&01#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\#Wave\Device Parameters\MSFX\0";
            bt.keys.Add(ms,new Node {
                [CapturePlan.Category]=Field.Text(CapturePlan.AnyNode),
                [CapturePlan.Efx]=Field.Text(CapturePlan.MicrosoftProxy)
            });
            var item=HaloWave.Resolve(bt,CapturePlan.Prefix+One);
            Assert(item.MediaId==@"BTHHFENUM\BthHFPAudio\7&1234abcd&0&01" && item.Native==ms && !item.Active(bt),"exact HFP Wave scope");
            int combined=TestCombinedRestore(bt,item);
            int interrupted=0;
            var original=bt.Fresh();
            foreach(bool restore in new[]{false,true}){
                for(int i=1;i<=5;++i) {
                    var test=bt.Fresh();
                    test.writes=0;
                    test.failAfter=i;
                    try {
                        using(var j=new TrialJournal(test)) {
                            if(restore) item.Restore(j); else item.Install(j);
                            test.failAfter=0;
                        }
                    } catch(InvalidOperationException e) when(e.Message=="simulated interruption") { interrupted++; }
                    Assert(test.Same(bt),"Wave edit failed to unwind");
                }
                using(var j=new TrialJournal(bt)){
                    if(restore) item.Restore(j); else item.Install(j);
                    j.Commit();
                }
                Assert(item.Active(bt)!=restore,"Wave attach/restore");
                if(!restore) {
                    var installed=bt.Read(item.AssociationKey);
                    Assert(installed.Has(CapturePlan.Category,Field.Text(CapturePlan.HfpNode)) &&
                        installed.Has(CapturePlan.Efx,Field.Text(CapturePlan.MicrosoftProxy)), "Wave mic only, keep proxy");
                    var tamper=bt.Fresh();
                    tamper.Read(item.AssociationKey)["vendor"]=Field.Text("unrelated");
                    try { item.Restore(tamper); throw new Exception("Removed another effect"); }
                    catch(IOException){}
                    Assert(tamper.writes==0,"foreign Wave edits preserved");
                }
            }
            Assert(interrupted==8 && bt.Same(original),"complete Wave restore or fault coverage");
            foreach (string bad in new[]{CapturePlan.Product,CapturePlan.Ks,CapturePlan.Jack}) {
                var mismatch=bt.Fresh();
                mismatch.Read(Props(One))[bad]=Field.Text("untrusted");
                try { HaloWave.Resolve(mismatch,CapturePlan.Prefix+One); throw new Exception("Unrecognized Wave accepted"); }
                catch(IOException){}
            }
            bt.Read(ms)[CapturePlan.Efx]=Field.Text("other");
            try { item.Install(bt); throw new Exception("Modified Microsoft proxy accepted"); } catch(IOException){}
            return interrupted+combined;
        }
        static int TestBluetooth(Fixture wired) {
            var bt = wired.Fresh();
            var props = bt.Read(Props(One));
            var fx = bt.Read(Fx(One));
            const string path = @"{2}.\\?\bthhfenum#bthhfpaudio#7&1234abcd&0&01#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\wave";
            props[CapturePlan.Ks] = Field.Text(path);
            props[CapturePlan.Jack] = Field.Text(CapturePlan.HfpNode);
            fx.Remove(CapturePlan.Disable);
            fx[CapturePlan.Category] = Field.Text(CapturePlan.AnyNode);
            fx[CapturePlan.Efx] = Field.Text(CapturePlan.MicrosoftProxy);
            var probe = bt.Run(One);
            Assert(probe.Status == "Candidate" && probe.HandsFree && !probe.GraphVerified, "native HFP profile");
            foreach (var wrong in new[] { path.Replace("bthhfpaudio", "btha2dp"), path.Replace("wave","topology"),
                    path.Replace("bthhfenum","bthenum"), path.Replace("1234abcd","unknown"), path.Replace("&0&","&&") }) {
                var bad = bt.Fresh();
                bad.Read(Props(One))[CapturePlan.Ks] = Field.Text(wrong);
                Assert(bad.Run(One,false,true).Status == "Skipped" && bad.writes == 0, "unrecognized HFP instance");
            }
            foreach (var name in new[] { CapturePlan.Efx, CapturePlan.Category, CapturePlan.Effect, CapturePlan.Modes, "other" }) {
                var bad = bt.Fresh();
                bad.Read(Fx(One))[name] = Field.Text("unknown");
                Assert(bad.Run(One,false,true).Status == "Skipped" && bad.writes == 0, "conflicting HFP effect");
            }
            var original=bt.Fresh();
            int failures=FailureCases(bt,false)+TestJournal(bt,false)+TestWave(bt);
            Assert(bt.Run(One,false,true).Status == "Registered", "install HFP");
            Assert(fx.Has(CapturePlan.Category,Field.Text(CapturePlan.AnyNode))
                && fx.Has(CapturePlan.Efx, Field.Text(CapturePlan.MicrosoftProxy)), "Windows HFP proxy changed");
            Assert(bt.Run(One).Status=="Bound", "HFP postflight");
            var lost=bt.Fresh();
            lost.Read(Props(One))[CapturePlan.Product]=Field.Text("花再 Halo Soundbar Hands-Free");
            lost.Read(Fx(One)).Remove(CapturePlan.Effect);
            lost.Run(One,true);
            Report Recover() => CapturePlan.Evaluate(lost,CapturePlan.Prefix+One,Owner,Image,Hash,true,true,true);
            Assert(Recover().Status=="Skipped","partial drift not eligible");
            lost.Read(Fx(One)).Remove(CapturePlan.Modes);
            Assert(lost.Run(One,true).Status=="Skipped","ordinary restore must not accept drift");
            Assert(Recover().Status=="Restored" && lost.Run(One).Status=="Candidate","known detached trial cleanup");
            var pinned=bt.Fresh();
            pinned.Read(Fx(One))[CapturePlan.Category]=Field.Text(CapturePlan.HfpNode);
            Assert(pinned.Run(One).Status=="Bound","specific HFP pin");
            var orphan=original.Fresh();
            orphan.Read(Fx(One))[CapturePlan.Category]=Field.Text(CapturePlan.HfpNode);
            Assert(orphan.Run(One).Status=="Skipped","no takeover of pre-existing pin");
            failures += FailureCases(bt,true)+TestJournal(bt,true);
            Assert(bt.Run(Two,false,true).Status=="Registered", "dual stack");
            Assert(bt.Run(One,true,true).Status=="Restored" && bt.Run(Two).Status=="Bound", "preserve other mic");
            Assert(bt.Run(Two,true,true).Status=="Restored" && bt.Run(One).HandsFree && bt.Same(original), "restore HFP byte-for-byte");
            return failures;
        }
        public static string Test() {
            var f = new Fixture();
            f.keys.Add(CapturePlan.Bindings, new Node());
            f.AddMic(One, "usb"); f.AddMic(Two, "HDAUDIO");
            var original = f.Fresh();
            Assert(f.Run(One).Status == "Candidate" && f.writes == 0, "dry run");
            int failures = FailureCases(f, false) + TestBluetooth(original);
            foreach (string key in new[] { CapturePlan.Modes, CapturePlan.Effect, "oem", "{opaque},100",
                                              "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14", "{legacy},1" }) {
                var conflict = original.Fresh();
                conflict.Read(Fx(One)).Add(key, Field.Text("other"));
                Assert(conflict.Run(One, false, true).Status == "Skipped" && conflict.writes == 0, "foreign effect " + key);
            }
            var pilot = original.Fresh();
            pilot.Read(Fx(One))[CapturePlan.Effect] = Field.Text("{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}");
            Assert(pilot.Run(One).Reason == "ProtectedStarPilot", "pilot");
            var disabled = original.Fresh();
            disabled.Read(Fx(One))[CapturePlan.Disable] = Field.Int(1);
            Assert(disabled.Run(One).Reason == "EnhancementsDisabled", "disabled");
            var unsupported = original.Fresh();
            unsupported.Read(Props(One))[CapturePlan.Ks] = Field.Text(@"{2}.\\?\root#media#0000#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\virtual");
            Assert(unsupported.Run(One).Reason == "UnsupportedBusOrJack", "virtual device");
            Assert(f.Run(One, owner: "S-1-5-21-0-2-3-999").Reason == "OwnerSidUnsupported", "invalid owner");
            foreach (var bad in new[] { One, "{0.0.0.00000000}." + One, CapturePlan.Prefix + One + @"\extra" }) {
                try { CapturePlan.GuidPart(bad); throw new Exception("bad id"); } catch (ArgumentException) {}
            }
            Assert(f.Run(One, false, true).Status == "Registered", "attach USB");
            Assert(f.Run(One).Status == "Bound", "attached state");
            Assert(f.Run(One, true).Status == "WouldRestore", "restore dry run");
            failures += FailureCases(f, true);
            Assert(f.Run(Two, pin: new string('9', 64)).Reason == "DifferentImage", "conflicting image");
            Assert(f.Run(One, true, true, owner: "S-1-5-21-1-2-3-1002").Status == "Skipped", "different owner");
            var tampered = f.Fresh();
            tampered.Read(Fx(One))[CapturePlan.Modes] = Field.Text("different");
            Assert(tampered.Run(One, true, true).Status == "Skipped" && tampered.writes == 0, "changed effects");
            tampered = f.Fresh();
            tampered.Read(CapturePlan.Inproc)["extra"] = Field.Text("different");
            Assert(tampered.Run(One, true, true).Status == "Skipped" && tampered.writes == 0, "changed shared registration");
            tampered = f.Fresh();
            tampered.Read(Props(One))[CapturePlan.Ks] = Field.Text(tampered.Read(Props(Two)).Text(CapturePlan.Ks));
            Assert(tampered.Run(One, true, true).Reason == "DifferentOwnerOrDeviceOrSchema", "endpoint reused");
            Assert(f.Run(Two, false, true).Status == "Registered", "attach HDAUDIO");
            Assert(f.Run(One, true, true).Status == "Restored", "detach USB");
            Assert(f.Run(Two).Status == "Bound" && f.Read(CapturePlan.Com) != null, "shared COM retained");
            Assert(f.Run(Two, true, true).Status == "Restored", "detach last");
            Assert(f.Run(One).Status == "Candidate" && f.Same(original), "byte-typed preimage lost");
            return "PASS: native HFP + wired, joint Wave/endpoint recovery, original Microsoft proxy retained, inventory, conflicts, identity, last-user restore, " + failures + " simulated edit interruptions.";
        }
    }
}
'@
$wave = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'HaloWave.cs') -Raw -Encoding UTF8
$wave = $wave.Substring($wave.IndexOf('namespace Lilt.Deployment'))
$journal = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'TrialJournal.cs') -Raw -Encoding UTF8
$journal = $journal.Substring($journal.IndexOf('namespace Lilt.Deployment'))
$restore = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'HaloRestore.cs') -Raw -Encoding UTF8
$restore = $restore.Substring($restore.IndexOf('namespace Lilt.Deployment'))
Add-Type -TypeDefinition ("using System.IO;" + [Environment]::NewLine + $policy + [Environment]::NewLine + $journal + [Environment]::NewLine + $wave + [Environment]::NewLine + $restore + [Environment]::NewLine + $tests)
[Lilt.Deployment.Fixture]::Test()
