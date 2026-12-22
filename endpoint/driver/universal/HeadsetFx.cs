// Local Windows x64 trial only. The undocumented policy client lets the audio
// service see its own two FX changes. The optional recovery only reverses
// Windows selecting this input for communications instead of the prior Y360.
using System;
using System.IO;
using System.Runtime.InteropServices;
namespace Lilt.Deployment {
    public static class HeadsetFx {
        [ComImport,Guid("870AF99C-171D-4F9E-AF0D-E63DF40C2BC9")]
        class Policy {}
        [ComImport,Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
        class Enumerator {}
        [ComImport,Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IEndpoints {
            void Reserved0();void Reserved1();
            void GetDevice([MarshalAs(UnmanagedType.LPWStr)]string id,out IFormatDevice dev);
        }
        [ComImport,Guid("D666063F-1587-4E43-81F1-B948E807363F"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IFormatDevice {
            void Activate(ref Guid iid,uint clsctx,IntPtr options,out IFormatClient client);
        }
        [ComImport,Guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IFormatClient {
            void Reserved0();void Reserved1();void Reserved2();void Reserved3();void Reserved4();
            void GetMixFormat(out IntPtr format);
        }
        // A visibility cycle can evict the OEM format cache. Query the format
        // without IAudioClient.Initialize, Start or access to microphone data.
        public static string MixFormat(string id) {
            CapturePlan.GuidPart(id);
            var e=(IEndpoints)new Enumerator();
            IFormatDevice dev=null;
            IFormatClient client=null;
            IntPtr fmt=IntPtr.Zero;
            try {
                e.GetDevice(id,out dev);
                Guid iid=typeof(IFormatClient).GUID;
                dev.Activate(ref iid,23,IntPtr.Zero,out client);
                client.GetMixFormat(out fmt);
                if(fmt==IntPtr.Zero)throw new IOException("Missing device format.");
                return Marshal.ReadInt32(fmt,4)+"Hz/"+Marshal.ReadInt16(fmt,2)+"ch";
            } finally {
                if(fmt!=IntPtr.Zero)Marshal.FreeCoTaskMem(fmt);
                if(client!=null)Marshal.ReleaseComObject(client);
                if(dev!=null)Marshal.ReleaseComObject(dev);
                Marshal.ReleaseComObject(e);
            }
        }
        [StructLayout(LayoutKind.Sequential)]
        struct Key {
            internal Guid Set;
            internal uint Pid;
            internal Key(string s) {
                var parts=s.Split(',');
                Set=Guid.Parse(parts[0]);Pid=uint.Parse(parts[1]);
            }
        }
        [StructLayout(LayoutKind.Explicit,Size=24)]
        struct Variant {
            [FieldOffset(0)] internal ushort Type;
            [FieldOffset(8)] internal IntPtr Pointer;
            [FieldOffset(8)] internal uint Count;
            [FieldOffset(16)] internal IntPtr Items;
        }
        [ComImport,Guid("F8679F50-850A-41CF-9C72-430F290290C8"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface IPolicy {
            void Slot0();void Slot1();void Slot2();void Slot3();
            void Slot4();void Slot5();void Slot6();void Slot7();
            [PreserveSig] int Read([MarshalAs(UnmanagedType.LPWStr)]string id,
                [MarshalAs(UnmanagedType.Bool)]bool effects,ref Key key,out Variant value);
            [PreserveSig] int Write([MarshalAs(UnmanagedType.LPWStr)]string id,
                [MarshalAs(UnmanagedType.Bool)]bool effects,ref Key key,ref Variant value);
            [PreserveSig] int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)]string id,int role);
            [PreserveSig] int SetEndpointVisibility([MarshalAs(UnmanagedType.LPWStr)]string id,
                [MarshalAs(UnmanagedType.Bool)]bool enabled);
        }
        // The only allowable changes reverse an automatic communications
        // selection of this exact headset. Both ordinary roles must still match
        // the prior Y360 on that side. An unrelated choice is always left alone.
        public static bool RestoreCommunications(string id,string[] before,string[] pairedPlayback=null) {
            var now=LiltTrialAudioState.ReadRoleIds();
            if(before==null || before.Length!=6 || now.Length!=6)throw new IOException("Invalid role snapshot.");
            bool mic=!DriverIdentity.Same(now[2],before[2]), speaker=!DriverIdentity.Same(now[5],before[5]);
            for(int i=0;i<6;i++)if(i!=2 && i!=5 && !DriverIdentity.Same(before[i],now[i]))
                throw new IOException("Other default audio settings changed.");
            if(!mic && !speaker)return false;
            if(mic && (!DriverIdentity.Same(now[2],id) || !DriverIdentity.Same(before[2],before[0]) ||
                !DriverIdentity.Same(before[2],before[1])))throw new IOException("Unrelated communications input change.");
            if(speaker && (pairedPlayback==null || !Array.Exists(pairedPlayback,x=>DriverIdentity.Same(x,now[5])) ||
                !DriverIdentity.Same(before[5],before[3]) || !DriverIdentity.Same(before[5],before[4])))
                throw new IOException("Unrelated communications output change.");
            string Render(string ep) {
                const string prefix="{0.0.0.00000000}.";
                if(!ep.StartsWith(prefix,StringComparison.Ordinal)||!Guid.TryParseExact(ep.Substring(prefix.Length),"B",out var g)||g==Guid.Empty)
                    throw new IOException("Unexpected render endpoint ID.");
                return @"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\"+g.ToString("B");
            }
            using(var h=new RegistryTransaction(false)){
                string was=CapturePlan.Capture+"\\"+CapturePlan.GuidPart(before[2]);
                string target=CapturePlan.Capture+"\\"+CapturePlan.GuidPart(id);
                if(h.Read(was+@"\Properties")?.Text(CapturePlan.Product)!="Star Y360" ||
                    !DriverIdentity.Same(h.Read(was+@"\FxProperties")?.Text(CapturePlan.Effect),"{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}") ||
                    h.Read(target+@"\Properties")?.Text(CapturePlan.Product)!=HeadsetGuard.Product ||
                    LiltTrialAudioState.CaptureState(before[2])!=1)throw new IOException("Prior Y360 or trial input changed.");
                if(speaker) {
                    string product=h.Read(Render(now[5])+@"\Properties")?.Text(CapturePlan.Product);
                    if(h.Read(Render(before[5])+@"\Properties")?.Text(CapturePlan.Product)!="Star Y360" ||
                        h.Read(Render(before[5]))?.Has("DeviceState",Field.Int(1))!=true ||
                        (product!=HeadsetGuard.Product && product!="AirPods Pro - Find My"))
                        throw new IOException("Prior Y360 or paired playback changed.");
                }
            }
            var p=(IPolicy)new Policy();
            try {
                foreach(int i in new[]{2,5}) {
                    if(DriverIdentity.Same(before[i],now[i]))continue;
                    var current=LiltTrialAudioState.ReadRoleIds();
                    if(DriverIdentity.Same(current[i],before[i]))continue;
                    if(!DriverIdentity.Same(current[i],now[i]))throw new IOException("New communication endpoint selection.");
                    Marshal.ThrowExceptionForHR(p.SetDefaultEndpoint(before[i],2));
                    Operations+=i==2?"RESTORED_PRIOR_COMMUNICATIONS_INPUT ":"RESTORED_PRIOR_COMMUNICATIONS_OUTPUT ";
                    System.Threading.Thread.Sleep(180);
                }
                now=LiltTrialAudioState.ReadRoleIds();
                for(int i=0;i<6;i++)if(!DriverIdentity.Same(now[i],before[i]))throw new IOException("Default role restoration failed.");
                return true;
            } finally {Marshal.ReleaseComObject(p);}
        }
        public static void RefreshCapture(string id,string owner,string hash,string expected,bool recovery=false) {
            if(string.IsNullOrEmpty(expected)||HeadsetGuard.State(id,owner,hash,!recovery)!=expected ||
                LiltTrialAudioState.CaptureState(id)!=1 ||
                Array.Exists(LiltTrialAudioState.ReadRoleIds(),role=>DriverIdentity.Same(role,id)))
                throw new IOException("Cannot refresh a default or changed input.");
            if(recovery) {
                if(!RegistryTransaction.IsConsoleOwner(owner,System.Diagnostics.Process.GetCurrentProcess().SessionId) ||
                    !LiltTrialAudioState.AllCaptureIdle(id,true) || Read(id)!="ProxyOk modes=Absent mfx=Absent")
                    throw new IOException("Unsafe recovery state.");
            } else HeadsetGuard.CheckSession(id,owner);
            var p=(IPolicy)new Policy();
            try {
                Marshal.ThrowExceptionForHR(p.SetEndpointVisibility(id,false));
                try {
                    for(int i=0;i<25 && LiltTrialAudioState.CaptureState(id)!=2;i++)System.Threading.Thread.Sleep(60);
                    if(LiltTrialAudioState.CaptureState(id)!=2)throw new IOException("Recording endpoint did not enter disabled state.");
                    Operations+="CAPTURE_DISABLED ";
                } finally {
                    // The exact original ID is always re-enabled. Never replace it
                    // with a device discovered by name, index or new default.
                    bool enabled=false;
                    for(int attempt=0;attempt<4 && !enabled;attempt++) {
                        int hr=p.SetEndpointVisibility(id,true);
                        for(int poll=0;poll<15 && hr>=0;poll++) {
                            try {if(LiltTrialAudioState.CaptureState(id)==1){enabled=true;break;}}
                            catch(COMException){}
                            System.Threading.Thread.Sleep(70);
                        }
                        if(!enabled)System.Threading.Thread.Sleep(150);
                    }
                    if(!enabled)throw new IOException("The original capture endpoint could not be re-enabled.");
                    Operations+="CAPTURE_ENABLED ";
                }
            } finally {Marshal.ReleaseComObject(p);}
        }
        [DllImport("ole32.dll")]static extern int PropVariantClear(ref Variant value);
        [DllImport("propsys.dll",ExactSpelling=true)]
        static extern int InitPropVariantFromStringVector(
            [MarshalAs(UnmanagedType.LPArray,ArraySubType=UnmanagedType.LPWStr,SizeParamIndex=1)]string[] strings,
            uint count,out Variant v);
        public static string Operations {get;private set;}="";
        // The registry backend has already opened the exact FX key with normal
        // write access. The journal checks the actual post-image on every exit.
        internal static void Publish(string id,string name,Field field,bool remove) {
            CapturePlan.GuidPart(id);
            if(IntPtr.Size!=8 || !HeadsetSlot.Fx.Has(name,field))
                throw new IOException("Outside isolated FX scope.");
            var p=(IPolicy)new Policy();
            var v=new Variant();
            try {
                if(Match(p,id,CapturePlan.Efx,Field.Text(CapturePlan.MicrosoftProxy))!="Match")
                    throw new IOException("Unrecognized policy FX store.");
                var state=Match(p,id,name,field);
                if(remove && state=="Absent")return;
                if(state!=(remove?"Match":"Absent"))throw new IOException("FX store conflict.");
                var key=new Key(name);
                if(!remove) {
                    if(field.Data is string text) {
                        v.Type=31;v.Pointer=Marshal.StringToCoTaskMemUni(text);
                    } else if(field.Data is string[] values) {
                        Marshal.ThrowExceptionForHR(InitPropVariantFromStringVector(values,(uint)values.Length,out v));
                    } else throw new IOException("Unsupported value type.");
                }
                int hr=p.Write(id,true,ref key,ref v);
                Operations+=(remove?"DEL_":"ADD_")+(name==CapturePlan.Effect?"MFX_":"MODES_")+hr.ToString("X8")+" ";
                // FX endpoint setters can be unsupported. Ordinary registry writes
                // are still limited to previously absent fields and no ACL edits.
            } finally {PropVariantClear(ref v);Marshal.ReleaseComObject(p);}
        }
        static string Match(IPolicy policy,string id,string name,Field expected) {
            var key=new Key(name);
            int status=policy.Read(id,true,ref key,out var v);
            try {
                if(status==unchecked((int)0x80070490)||status==unchecked((int)0x80070002)||
                    (status>=0&&v.Type==0))return "Absent";
                if(status<0)return "Unavailable-"+status.ToString("X8");
                if(expected.Data is string s && v.Type==31 && v.Pointer!=IntPtr.Zero)
                    return DriverIdentity.Same(Marshal.PtrToStringUni(v.Pointer),s)?"Match":"Mismatch";
                if(expected.Data is string[] values && v.Type==0x101f && v.Count==values.Length && v.Items!=IntPtr.Zero) {
                    for(int i=0;i<values.Length;i++) {
                        var p=Marshal.ReadIntPtr(v.Items,i*IntPtr.Size);
                        if(p==IntPtr.Zero || !DriverIdentity.Same(Marshal.PtrToStringUni(p),values[i]))return "Mismatch";
                    }
                    return "Match";
                }
                return "OtherType-"+v.Type;
            } finally { PropVariantClear(ref v); }
        }
        public static string Read(string id) {
            CapturePlan.GuidPart(id);
            if(IntPtr.Size!=8)throw new IOException("x64 only.");
            var p=(IPolicy)new Policy();
            try {
                string proxy=Match(p,id,CapturePlan.Efx,Field.Text(CapturePlan.MicrosoftProxy));
                if(proxy!="Match")return "Proxy-"+proxy;
                return "ProxyOk modes="+Match(p,id,CapturePlan.Modes,HeadsetSlot.Fx[CapturePlan.Modes])+
                    " mfx="+Match(p,id,CapturePlan.Effect,HeadsetSlot.Fx[CapturePlan.Effect]);
            } finally {Marshal.ReleaseComObject(p);}
        }
    }
}
