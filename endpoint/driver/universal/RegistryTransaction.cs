// Machine registry backend. Normally uses an OS transaction. Only the
// named HFP trial and verified adapter use per-device compensation journals.
// No backup privileges, ACL rewrites, service restarts, or DLL loading.
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
namespace Lilt.Deployment {
    public sealed class RegistryTransaction : IHive, IDisposable {
        const int ReadKey = 0x20019, SetValue = 2, Native64 = 0x100;
        static readonly IntPtr Machine = new IntPtr(unchecked((int)0x80000002));
        readonly SafeFileHandle txn;
        readonly string haloGuid;
        readonly HaloWave wave;
#if HEADSET_TRIAL
        readonly bool headsetOnly;
        RegistryTransaction(string id,bool headset) {
            haloGuid=CapturePlan.GuidPart(id);
            headsetOnly=headset;
        }
        public static TrialJournal OpenHeadsetJournal(string id) =>
            new TrialJournal(new RegistryTransaction(id,true));
        void CheckHeadsetFields(string path,Node fields,bool deleteKey) {
            if(!headsetOnly || path!=CapturePlan.Capture+"\\"+haloGuid+@"\FxProperties")return;
            if(deleteKey || fields.Count!=1)
                throw new UnauthorizedAccessException("Only one dedicated MFX property may be changed.");
            foreach(var pair in fields)
                if(!HeadsetSlot.Fx.Has(pair.Key,pair.Value))
                    throw new UnauthorizedAccessException("Original endpoint properties are read-only.");
        }
#endif
#if ADAPTIVE
        readonly bool adaptive;
        internal RegistryTransaction(string id, HaloWave native) {
            haloGuid=CapturePlan.GuidPart(id);
            adaptive=true;
            if(native!=null && !native.EndpointId.Equals(id,StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Different Wave target.");
            wave=native;
        }
#endif
        internal RegistryTransaction(HaloWave target) {
            haloGuid=CapturePlan.GuidPart(target.EndpointId);
            wave=target;
        }
        public static TrialJournal OpenWaveJournal(HaloWave target) {
            if (target == null) throw new ArgumentNullException(nameof(target));
            return new TrialJournal(new RegistryTransaction(target));
        }
        public static TrialJournal OpenHaloJournal(string haloEndpoint) {
            return new TrialJournal(new RegistryTransaction(haloEndpoint));
        }
        internal RegistryTransaction(string haloEndpoint) { haloGuid=CapturePlan.GuidPart(haloEndpoint); }
        bool done;
        [StructLayout(LayoutKind.Sequential)]
        struct Attributes {
            public int Length;
            public IntPtr Descriptor;
            public int Inherit;
        }
        [DllImport("ktmw32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
        static extern SafeFileHandle CreateTransaction(IntPtr security, IntPtr id, int options,
            int isolation, int flags, int timeout, string description);
        [DllImport("ktmw32.dll", SetLastError=true)] static extern bool CommitTransaction(SafeFileHandle t);
        [DllImport("ktmw32.dll", SetLastError=true)] static extern bool RollbackTransaction(SafeFileHandle t);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegOpenKeyTransactedW(IntPtr root, string subkey, int opts, int access,
            out SafeRegistryHandle key, SafeFileHandle tx, IntPtr param);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegCreateKeyTransactedW(IntPtr root, string subkey, int reserved, IntPtr name,
            int options, int access, ref Attributes attrs, out SafeRegistryHandle key, out int disposition,
            SafeFileHandle tx, IntPtr param);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegDeleteKeyTransactedW(IntPtr root, string subkey, int access, int reserved,
            SafeFileHandle tx, IntPtr param);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegOpenKeyExW(IntPtr root,string path,int options,int access,out SafeRegistryHandle key);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegCreateKeyExW(IntPtr root,string path,int reserved,IntPtr name,int options,int access,
            ref Attributes attrs,out SafeRegistryHandle key,out int created);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegDeleteKeyExW(IntPtr root,string path,int access,int reserved);
        [DllImport("kernel32.dll")] static extern uint WTSGetActiveConsoleSessionId();
        [DllImport("wtsapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        static extern bool WTSQuerySessionInformationW(IntPtr server, uint session, int kind,
            out IntPtr text, out uint bytes);
        [DllImport("wtsapi32.dll")] static extern void WTSFreeMemory(IntPtr text);

        public static bool IsConsoleOwner(string sid, int processSession) {
            uint session = WTSGetActiveConsoleSessionId();
            if (session == uint.MaxValue || session == 0 || session != processSession) return false;
            string ReadIdentity(int infoClass) {
                if (!WTSQuerySessionInformationW(IntPtr.Zero, session, infoClass, out var text, out var bytes))
                    throw new Win32Exception(Marshal.GetLastWin32Error());
                try { return bytes >= 2 ? Marshal.PtrToStringUni(text) : null; }
                finally { WTSFreeMemory(text); }
            }
            string user = ReadIdentity(5), domain = ReadIdentity(7);
            if (string.IsNullOrEmpty(user) || string.IsNullOrEmpty(domain)) return false;
            var account = new NTAccount(domain, user);
            return account.Translate(typeof(SecurityIdentifier)).Value == sid;
        }

        public RegistryTransaction(bool apply) {
            if (apply) {
                txn = CreateTransaction(IntPtr.Zero, IntPtr.Zero, 0, 0, 0, 0, "Lilt capture configuration");
                if (txn.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            }
        }
        RegistryKey Open(string path, bool edit = false, bool create = false) {
            if (done) throw new ObjectDisposedException(nameof(RegistryTransaction));
            if (haloGuid != null && (edit || create)) {
#if HEADSET_TRIAL
                if(headsetOnly) {
                    if(!HeadsetSlot.MayWrite(haloGuid,path,create))
                        throw new UnauthorizedAccessException("Outside the isolated headset capture scope.");
                } else
#endif
#if ADAPTIVE
                if (adaptive && (path==Adaptive.Receipts || path==Adaptive.Receipts+"\\"+haloGuid ||
                    (wave!=null && (path==wave.Root || path==wave.AssociationKey)))) {
                    // The only optional paths are this adapter's own receipt and native pair.
                } else if (!adaptive && wave!=null) {
#else
                if (wave != null) {
#endif
                    if (path != wave.Root && path != wave.AssociationKey)
                        throw new UnauthorizedAccessException("Only this Wave filter association is writable.");
                } else if (path != @"SOFTWARE\Lilt" && path != @"SOFTWARE\Lilt\Capture" &&
                    path != CapturePlan.Bindings && path != CapturePlan.Bindings + "\\" + haloGuid &&
                    path != CapturePlan.Com && path != CapturePlan.Inproc && path != CapturePlan.Apo &&
                    !(!create && path == CapturePlan.Capture + "\\" + haloGuid + @"\FxProperties"))
                    throw new UnauthorizedAccessException("Outside the selected capture device scope.");
            }
            if (txn == null && haloGuid == null) {
                if (edit || create) throw new InvalidOperationException("Read-only inventory.");
                return Registry.LocalMachine.OpenSubKey(path, false);
            }
            SafeRegistryHandle key;
            int status, access = ReadKey | Native64 | (edit ? SetValue : 0);
            if (create) {
                // Never grant the interactive account administrative writes to its own binding.
                // This ACL is for our new keys only. Existing device ACLs are never modified.
                var sd = new RawSecurityDescriptor("O:BAD:P(A;CI;KA;;;BA)(A;CI;KA;;;SY)(A;CI;KR;;;LS)(A;CI;KR;;;BU)(A;CI;KR;;;AC)");
                var bytes = new byte[sd.BinaryLength];
                sd.GetBinaryForm(bytes, 0);
                var pinned = GCHandle.Alloc(bytes, GCHandleType.Pinned);
                int created;
                try {
                    var sa = new Attributes { Length = Marshal.SizeOf<Attributes>(), Descriptor = pinned.AddrOfPinnedObject() };
                    status = haloGuid != null ? RegCreateKeyExW(Machine,path,0,IntPtr.Zero,0,access,ref sa,out key,out created)
                        : RegCreateKeyTransactedW(Machine, path, 0, IntPtr.Zero, 0, access,
                        ref sa, out key, out created, txn, IntPtr.Zero);
                } finally { pinned.Free(); }
                if (status == 0 && created != 1) {
                    key.Dispose();
                    throw new IOException("Target already exists: " + path);
                }
            } else {
                status = haloGuid != null ? RegOpenKeyExW(Machine,path,0,access,out key)
                    : RegOpenKeyTransactedW(Machine, path, 0, access, out key, txn, IntPtr.Zero);
            }
            if (status != 0) {
                key?.Dispose();
                if (!edit && !create && (status == 2 || status == 3)) return null;
                throw new Win32Exception(status, "Unable to open " + path + " (Win32 " + status + ")");
            }
            return RegistryKey.FromHandle(key, RegistryView.Registry64);
        }
        // Existing ancestors must also be protected. A writable parent could replace a child.
        public static void RequireProtected(string sddl, bool fileSystem) {
            var sd = new RawSecurityDescriptor(sddl);
            bool Trusted(SecurityIdentifier sid) =>
                sid.IsWellKnown(WellKnownSidType.LocalSystemSid) ||
                sid.IsWellKnown(WellKnownSidType.BuiltinAdministratorsSid) ||
                sid.Value == "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"; // TrustedInstaller
            if (sd.Owner == null || !Trusted(sd.Owner) || sd.DiscretionaryAcl == null)
                throw new UnauthorizedAccessException("Unexpected owner or missing DACL.");
            int mask = 0x500D0000 | (fileSystem ? 0x156 : 0x26); // write/all, delete, owner/DACL, write data/values
            foreach (GenericAce item in sd.DiscretionaryAcl) {
                if ((item.AceFlags & AceFlags.InheritOnly) != 0) continue;
                if (!(item is CommonAce ace)) throw new UnauthorizedAccessException("Unsupported ACL type.");
                if (ace.AceQualifier == AceQualifier.AccessAllowed && (ace.AccessMask & mask) != 0 &&
                    !Trusted(ace.SecurityIdentifier)) throw new UnauthorizedAccessException("Untrusted write access.");
            }
        }
        void CheckManagedKey(RegistryKey key, string path) {
            if ((txn != null || haloGuid != null) && ((wave != null && (path == wave.Root || path == wave.AssociationKey))
                || path.StartsWith(@"SOFTWARE\Lilt", StringComparison.OrdinalIgnoreCase)
                || path.StartsWith(@"SOFTWARE\Classes\", StringComparison.OrdinalIgnoreCase))) {
                var sddl = key.GetAccessControl().GetSecurityDescriptorSddlForm(AccessControlSections.Owner | AccessControlSections.Access);
                RequireProtected(sddl, false);
            }
        }
        public void CheckAncestors(bool createMissing) {
            if (txn == null) throw new InvalidOperationException("Requires a transaction.");
            foreach (var path in new[] { @"SOFTWARE\Lilt", @"SOFTWARE\Lilt\Capture", CapturePlan.Bindings }) {
                using var key = Open(path);
                if (key != null) CheckManagedKey(key, path);
                else if (createMissing) Create(path, new Node());
                else throw new IOException("Missing binding root.");
            }
        }
        static Node Snapshot(RegistryKey key) {
            var n = new Node { Children = key.GetSubKeyNames() };
            foreach (var name in key.GetValueNames()) {
                var kind = key.GetValueKind(name);
                var data = key.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames);
                n.Add(name, new Field(kind, data));
            }
            return n;
        }
        public Node Read(string path) {
            using var key = Open(path);
            if (key != null) CheckManagedKey(key, path);
            return key == null ? null : Snapshot(key);
        }
        void Write(string path, Node spec, bool create) {
#if HEADSET_TRIAL
            CheckHeadsetFields(path,spec,false);
#endif
            using var key = Open(path, true, create);
            CheckManagedKey(key, path);
            var before = Snapshot(key);
            foreach (var item in spec) {
                if (before.ContainsKey(item.Key)) throw new IOException("Refusing to overwrite existing value.");
#if HEADSET_TRIAL
                if(headsetOnly && path==CapturePlan.Capture+"\\"+haloGuid+@"\FxProperties") {
                    HeadsetFx.Publish(CapturePlan.Prefix+haloGuid,item.Key,item.Value,false);
                    var now=Snapshot(key);
                    if(now.Has(item.Key,item.Value))continue;
                    if(now.ContainsKey(item.Key))throw new IOException("Unexpected policy value.");
                }
#endif
                key.SetValue(item.Key, item.Value.Data, item.Value.Kind);
            }
            var after = Snapshot(key);
            foreach (var item in spec)
                if (!after.Has(item.Key, item.Value)) throw new IOException("Registry read-back mismatch.");
        }
        public void Create(string path, Node fields) => Write(path, fields, true);
        public void SetNew(string path, Node fields) => Write(path, fields, false);
        public void Remove(string path, Node fields, bool deleteKey) {
#if HEADSET_TRIAL
            CheckHeadsetFields(path,fields,deleteKey);
#endif
            using (var key = Open(path, true)) {
                CheckManagedKey(key, path);
                var before = Snapshot(key);
                if (deleteKey && !before.Exact(fields)) throw new IOException("Refusing to remove modified key.");
                foreach (var item in fields) {
                    if (!before.Has(item.Key, item.Value)) throw new IOException("Refusing to remove changed value.");
#if HEADSET_TRIAL
                    if(headsetOnly && path==CapturePlan.Capture+"\\"+haloGuid+@"\FxProperties") {
                        try {HeadsetFx.Publish(CapturePlan.Prefix+haloGuid,item.Key,item.Value,true);}
                        catch(Exception e) when(e is IOException || e is COMException) {
                            // Disconnects may make the policy service unavailable.
                            // An exact registry inverse must still be attempted.
                        }
                        var now=Snapshot(key);
                        if(!now.ContainsKey(item.Key))continue;
                        if(!now.Has(item.Key,item.Value))throw new IOException("FX removal conflict.");
                    }
#endif
                    key.DeleteValue(item.Key, true);
                }
                var after = Snapshot(key);
                foreach (var item in fields)
                    if (after.ContainsKey(item.Key)) throw new IOException("Registry restore read-back mismatch.");
            }
            if (deleteKey) {
                if (haloGuid != null && path.StartsWith(CapturePlan.Capture, StringComparison.OrdinalIgnoreCase))
                    throw new UnauthorizedAccessException("Cannot remove an endpoint key.");
                int status = haloGuid != null ? RegDeleteKeyExW(Machine,path,Native64,0)
                    : RegDeleteKeyTransactedW(Machine, path, Native64, 0, txn, IntPtr.Zero);
                if (status != 0) throw new Win32Exception(status);
            }
        }
        public void Commit() {
            if (done || txn == null) throw new InvalidOperationException("No active registry transaction.");
            if (!CommitTransaction(txn)) throw new Win32Exception(Marshal.GetLastWin32Error());
            done = true;
        }
        public void Dispose() {
            if (txn != null) {
                if (!done) RollbackTransaction(txn);
                txn.Dispose();
            }
            done = true;
        }
    }
}
