// Per-instance Wave filter, never an extension INF matching all BTHHFENUM
// devices. MSFX is read-only. Only the previously absent FX and FX\0 keys
// can be created. The association excludes the render node on this filter.
using System;
using System.IO;
using System.Linq;
namespace Lilt.Deployment {
    public sealed class HaloWave {
        const string ProductName="花再 Halo Soundbar Hands-Free";
        const string AudioClass="{6994ad04-93ef-11d0-a3cc-00a0c9223196}";
        readonly bool anyNative;
        public readonly string MediaId, EndpointId, Ks, Root;
        public string AssociationKey => Root + @"\0";
        public string Native => Root.Substring(0,Root.Length-2) + @"MSFX\0";
        public string EndpointFx => CapturePlan.Capture + "\\" + CapturePlan.GuidPart(EndpointId) + @"\FxProperties";
        static readonly Node Proxy = new Node {
            [CapturePlan.Category]=Field.Text(CapturePlan.AnyNode),
            [CapturePlan.Efx]=Field.Text(CapturePlan.MicrosoftProxy)
        };
        static Node WaveSpec() {
            var n=new Node {
                [CapturePlan.Category]=Field.Text(CapturePlan.HfpNode),
                [CapturePlan.Efx]=Field.Text(CapturePlan.MicrosoftProxy)
            };
            foreach(var entry in CapturePlan.fxSpec) n.Add(entry.Key,entry.Value);
            return n;
        }
        HaloWave(string endpointId, string ks, bool anyNative) {
            this.anyNative=anyNative;
            string instance=ks.Split('#')[2];
            MediaId=@"BTHHFENUM\BthHFPAudio\"+instance;
            EndpointId=endpointId;
            Ks=ks;
            Root=@"SYSTEM\CurrentControlSet\Control\DeviceClasses\"+AudioClass+@"\##?#"+
                MediaId.Replace('\\','#')+"#"+AudioClass+@"\#Wave\Device Parameters\FX";
        }
        static bool IsProxy(Node n) => n != null && n.Children.Length==0 && n.Count==2 &&
            string.Equals(n.Text(CapturePlan.Category),Proxy.Text(CapturePlan.Category),StringComparison.OrdinalIgnoreCase) &&
            string.Equals(n.Text(CapturePlan.Efx),Proxy.Text(CapturePlan.Efx),StringComparison.OrdinalIgnoreCase);
        // The original trial must remain product-scoped for its own recovery.
        public static HaloWave Resolve(IHive hive, string id) => ResolveInner(hive,id,false);
        public static HaloWave ResolveNative(IHive hive, string id) => ResolveInner(hive,id,true);
        // A headset may use identical KS paths and jack types on both sides.
        // Inspect the existing Wave store without returning a writable handle.
        internal static bool SharedHeadsetUnmodified(IHive hive,string id,string ks) {
            if(!CapturePlan.HandsFree(ks,CapturePlan.HeadsetNode))return false;
            var check=new HaloWave(id,ks,true);
            return IsProxy(hive.Read(check.Native)) && hive.Read(check.Root)==null && hive.Read(check.AssociationKey)==null;
        }
        static HaloWave ResolveInner(IHive hive, string id, bool anyNative) {
            var p=hive.Read(CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id)+@"\Properties");
            if (p==null || (!anyNative && p.Text(CapturePlan.Product)!=ProductName) ||
                !string.Equals(p.Text(CapturePlan.Jack),CapturePlan.HfpNode,StringComparison.OrdinalIgnoreCase) ||
                !CapturePlan.HandsFree(p.Text(CapturePlan.Ks),p.Text(CapturePlan.Jack))) throw new IOException("Unexpected Halo capture interface.");
            var target=new HaloWave(id,p.Text(CapturePlan.Ks),anyNative);
            if (!IsProxy(hive.Read(target.Native))) throw new IOException("Unexpected native Microsoft HFP proxy.");
            return target;
        }
        public bool Active(IHive hive) {
            var current=ResolveInner(hive,EndpointId,anyNative);
            if (current.Ks!=Ks) throw new IOException("The physical Halo interface changed.");
            var root=hive.Read(Root);
            var child=hive.Read(AssociationKey);
            if (root==null && child==null) return false;
            if (root?.Count!=0 || root.Children.Length!=1 || root.Children[0]!="0" || child?.Exact(WaveSpec())!=true)
                throw new IOException("Unknown or modified Wave filter effects; leaving them untouched.");
            return true;
        }
        public void Install(IHive hive) {
            if (Active(hive)) throw new IOException("Wave filter already attached.");
            hive.Create(Root,new Node());
            hive.Create(AssociationKey,WaveSpec());
            if (!Active(hive)) throw new IOException("Incomplete HFP Wave association.");
        }
        public void Restore(IHive hive) {
            if (!Active(hive)) throw new IOException("HFP Wave association missing.");
            hive.Remove(AssociationKey,WaveSpec(),true);
            hive.Remove(Root,new Node(),true);
            if (Active(hive)) throw new IOException("HFP Wave association remains.");
        }
    }
}
