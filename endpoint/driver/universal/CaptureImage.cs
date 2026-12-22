// Only an embedded, build-pinned x64 device DLL can be provisioned.
// No path, certificate, hash or program name can be supplied by the client.
using System;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
namespace Lilt.Deployment {
    internal sealed class CaptureImage:IDisposable {
        static readonly string Programs=Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        static readonly string Home=Path.Combine(Programs,"Lilt");
        static readonly string Folder=Path.Combine(Home,"Audio");
        internal static readonly string PathName=Path.Combine(Folder,"LiltCaptureUniversal.dll");
        FileStream lease;
        bool created,createdAudio,createdRoot,keep;
        [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
        struct FileSubject {public uint Size;public IntPtr Name,Handle,Known;}
        [StructLayout(LayoutKind.Sequential)]
        struct TrustData {
            public uint Size;public IntPtr Policy,Sip;
            public uint UI,Revocation,Choice;public IntPtr File;
            public uint Action;public IntPtr State,Url;
            public uint Flags,Context;public IntPtr Signatures;
        }
        [DllImport("wintrust.dll",ExactSpelling=true)]static extern int WinVerifyTrust(IntPtr hwnd,ref Guid action,ref TrustData data);
        static void Trust(FileStream file,string path) {
            var op=new Guid("00AAC56B-CD44-11D0-8CC2-00C04FC295EE");
            var subject=new FileSubject{Size=(uint)Marshal.SizeOf(typeof(FileSubject)),Name=Marshal.StringToCoTaskMemUni(path),Handle=file.SafeFileHandle.DangerousGetHandle()};
            var ptr=Marshal.AllocHGlobal(Marshal.SizeOf(subject));
            try {
                Marshal.StructureToPtr(subject,ptr,false);
                var data=new TrustData{Size=(uint)Marshal.SizeOf(typeof(TrustData)),UI=2,Choice=1,File=ptr,Flags=0x1000|0x80,Action=1};
                try {
                    if(WinVerifyTrust(new IntPtr(-1),ref op,ref data)!=0)throw new IOException("SignatureRequired");
                } finally {
                    data.Action=2;
                    WinVerifyTrust(new IntPtr(-1),ref op,ref data);
                    GC.KeepAlive(file);
                }
            } finally {Marshal.FreeHGlobal(ptr);Marshal.FreeCoTaskMem(subject.Name);}
        }
        internal static string Digest(Stream stream) {
            using(var sha=SHA256.Create())return BitConverter.ToString(sha.ComputeHash(stream)).Replace("-","");
        }
        internal static bool Supplied => BuildPin.Value.Length==64 &&
            Assembly.GetExecutingAssembly().GetManifestResourceInfo("Lilt.Device.Image")!=null;
        static void CheckPath(string path,bool dir) {
            if((File.GetAttributes(path)&FileAttributes.ReparsePoint)!=0)throw new IOException("RedirectedPath");
            var parts=System.Security.AccessControl.AccessControlSections.Owner|System.Security.AccessControl.AccessControlSections.Access;
            var sddl=dir?Directory.GetAccessControl(path,parts).GetSecurityDescriptorSddlForm(parts)
                :File.GetAccessControl(path,parts).GetSecurityDescriptorSddlForm(parts);
            RegistryTransaction.RequireProtected(sddl,true);
        }
        static bool DirectorySafe(string path) {
            bool create=!Directory.Exists(path);
            if(create)Directory.CreateDirectory(path);
            CheckPath(path,true);
            return create;
        }
        public void Prepare() {
            if(!Supplied || !Environment.Is64BitProcess)throw new IOException("SignatureRequired");
            CheckPath(Programs,true);
            createdRoot=DirectorySafe(Home);createdAudio=DirectorySafe(Folder);
            if(!File.Exists(PathName)) {
                using(var input=Assembly.GetExecutingAssembly().GetManifestResourceStream("Lilt.Device.Image")) {
                    if(input==null || input.Length<4096 || input.Length>32*1024*1024 || Digest(input)!=BuildPin.Value)
                        throw new IOException("BadPayload");
                    input.Position=0;
                    using(var output=new FileStream(PathName,FileMode.CreateNew,FileAccess.Write,FileShare.None)){
                        created=true; input.CopyTo(output);output.Flush(true);
                    }
                }
            }
            CheckPath(PathName,false);
            lease=new FileStream(PathName,FileMode.Open,FileAccess.Read,FileShare.Read);
            if(lease.Length<4096 || lease.Length>32*1024*1024 || Digest(lease)!=BuildPin.Value)
                throw new IOException("DifferentImage");
            lease.Position=0;
            using(var reader=new BinaryReader(lease,Encoding.UTF8,true)) {
                if(reader.ReadUInt16()!=0x5A4D)throw new IOException("BadPayload");
                lease.Position=60;
                int offset=reader.ReadInt32();
                if(offset<64 || offset>lease.Length-256)throw new IOException("BadPayload");
                lease.Position=offset;
                if(reader.ReadUInt32()!=0x4550 || reader.ReadUInt16()!=0x8664)throw new IOException("BadPayload");
                lease.Position=offset+22;
                if((reader.ReadUInt16()&0x2000)==0)throw new IOException("BadPayload");
                lease.Position=0;
                var bytes=Encoding.ASCII.GetString(reader.ReadBytes((int)lease.Length));
                if(!bytes.Contains("LILT_UNIVERSAL_CAPTURE_MFX_V1\0") || !bytes.Contains("DllGetClassObject\0"))
                    throw new IOException("BadPayload");
            }
            lease.Position=0;
            Trust(lease,PathName);
        }
        public void Keep(){keep=true;}
        public void Dispose() {
            lease?.Dispose();
            if(keep)return;
            // Never delete a preexisting DLL, a changed binary, or one still in use.
            if(created && File.Exists(PathName)) {
                using(var h=File.OpenRead(PathName))if(Digest(h)!=BuildPin.Value)throw new IOException("ImageNeedsReview");
                using(var h=new RegistryTransaction(false)) {
                    if(h.Read(CapturePlan.Inproc)!=null || (h.Read(CapturePlan.Bindings)?.Children.Length??0)>0)
                        throw new IOException("ImageInUse");
                }
                File.Delete(PathName);
            }
            if(createdAudio && Directory.Exists(Folder) && Directory.GetFileSystemEntries(Folder).Length==0)Directory.Delete(Folder);
            if(createdRoot && Directory.Exists(Home) && Directory.GetFileSystemEntries(Home).Length==0)Directory.Delete(Home);
        }
    }
}
