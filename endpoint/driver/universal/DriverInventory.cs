// cfgmgr32 inventory only. No changes to PnP, audio services, device state or ACLs.
using System;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
namespace Lilt.Deployment {
    public static class DriverInventory {
        [StructLayout(LayoutKind.Sequential)]
        struct Key {
            public Guid Set;
            public uint Code;
            public Key(string set,uint code){Set=new Guid(set);Code=code;}
        }
        const string Device="A45C254E-DF1C-4EFD-8020-67D146A850E0";
        const string Driver="A8B865DD-2E3D-4094-AD97-E593A70C75D6";
        const string Group="8C7ED206-3F8A-4827-B3AB-AE9E1FAEFC6C";
        const string Relation="4340A6C5-93FA-4706-972C-7B648008A5A7";
        [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)]
        static extern int CM_Locate_DevNodeW(out uint node,string id,uint flags);
        [DllImport("cfgmgr32.dll")]static extern int CM_Get_Parent(out uint node,uint child,uint flags);
        [DllImport("cfgmgr32.dll")]static extern int CM_Get_DevNode_Status(out uint status,out uint problem,uint node,uint flags);
        [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)]
        static extern int CM_Get_Device_IDW(uint node,StringBuilder id,uint size,uint flags);
        [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)]
        static extern int CM_Get_DevNode_PropertyW(uint node,ref Key key,out uint kind,[Out]byte[] buffer,ref uint bytes,uint flags);
        static byte[] Property(uint node,string group,uint index,uint kind) {
            var key=new Key(group,index);
            var buffer=new byte[16384];uint length=(uint)buffer.Length;
            if(CM_Get_DevNode_PropertyW(node,ref key,out var type,buffer,ref length,0)!=0 ||
                type!=kind || length>buffer.Length || length==0 || length%2!=0)return null;
            Array.Resize(ref buffer,(int)length);return buffer;
        }
        static string[] Strings(uint node,string set,uint index,bool multi=false) {
            byte[] bytes=Property(node,set,index,multi?0x2012u:18u);
            return bytes==null?Array.Empty<string>():Encoding.Unicode.GetString(bytes).Split(new char[]{'\0'},StringSplitOptions.RemoveEmptyEntries);
        }
        static string Single(uint node,string set,uint index) {
            var values=Strings(node,set,index);
            return values.Length==1?values[0]:null;
        }
        static string Container(uint node) {
            var bytes=Property(node,Group,2,13);
            return bytes?.Length==16?new Guid(bytes).ToString("B"):null;
        }
        static bool Healthy(uint node)=>CM_Get_DevNode_Status(out var status,out var problem,node,0)==0 &&
            (status&0x400)==0 && problem==0;
        public static DriverIdentity Get(string id) {
            CapturePlan.GuidPart(id);
            if(CM_Locate_DevNodeW(out var child,@"SWD\MMDEVAPI\"+id,0)!=0 ||
                CM_Get_Parent(out var parent,child,0)!=0)return null;
            var name=new StringBuilder(1024);
            if(CM_Get_Device_IDW(parent,name,(uint)name.Capacity,0)!=0)return null;
            var result=new DriverIdentity{
                Parent=name.ToString(),Hardware=Strings(parent,Device,3,true),Service=Single(parent,Device,6),
                BusProduct=Single(parent,"540B947E-8B40-45BC-A8A2-6A0B894CBDA2",4),
                Inf=Single(parent,Driver,5),Version=Single(parent,Driver,3),Container=Container(parent),
                CaptureContainer=Container(child),Children=Strings(parent,Relation,9,true),
                Healthy=Healthy(child)&&Healthy(parent)
            };
            var renders=result.Children.Where(x=>x.StartsWith(@"SWD\MMDEVAPI\{0.0.0.00000000}.",StringComparison.OrdinalIgnoreCase)).ToArray();
            if(renders.Length==1 && CM_Locate_DevNodeW(out var other,renders[0],0)==0 &&
                CM_Get_Parent(out var pair,other,0)==0 && pair==parent && Healthy(other) &&
                !string.IsNullOrEmpty(result.Container)&&Container(other)==result.Container) {
                result.MatchedRender=true;
            }
            return result;
        }
    }
}
