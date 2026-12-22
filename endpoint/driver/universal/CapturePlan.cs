// Pure deployment policy and edit list. No Windows API or filesystem operations.
// A plan must be recomputed in the same registry transaction as the edits.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.RegularExpressions;
using Microsoft.Win32;

namespace Lilt.Deployment {
    public sealed class Field {
        public readonly RegistryValueKind Kind;
        public readonly object Data;
        public Field(RegistryValueKind kind, object data) { Kind = kind; Data = data; }
        public static Field Text(string value) => new Field(RegistryValueKind.String, value);
        public static Field Int(int value) => new Field(RegistryValueKind.DWord, value);
        public bool Same(Field other) {
            if (other == null || Kind != other.Kind) return false;
            if (Data is string[] a) return other.Data is string[] b && a.SequenceEqual(b);
            return Equals(Data, other.Data);
        }
    }

    public sealed class Node : Dictionary<string, Field> {
        public string[] Children = Array.Empty<string>();
        public Node() : base(StringComparer.OrdinalIgnoreCase) {}
        public string Text(string key) =>
            TryGetValue(key, out var v) && v.Kind == RegistryValueKind.String ? v.Data as string : null;
        public bool Has(string key, Field value) => TryGetValue(key, out var v) && value.Same(v);
        public bool Exact(Node spec) =>
            Count == spec.Count && spec.All(x => Has(x.Key, x.Value)) &&
            new HashSet<string>(Children, StringComparer.OrdinalIgnoreCase).SetEquals(spec.Children);
    }

    public interface IHive {
        Node Read(string path);
        void Create(string path, Node fields);
        void SetNew(string path, Node fields);
        void Remove(string path, Node fields, bool deleteKey);
    }

    public sealed class Report {
        public string EndpointId { get; internal set; }
        public string Name { get; internal set; }
        public string Status { get; internal set; }
        public string Reason { get; internal set; }
        public bool HandsFree { get; internal set; }
        public bool GraphVerified => false;
    }

    public static class CapturePlan {
        public const string Id = "{745AED33-0088-4A9E-AC43-521A4EB9B751}";
        public const string Prefix = "{0.0.1.00000000}.";
        public const string Capture = @"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture";
        public const string Bindings = @"SOFTWARE\Lilt\Capture\Bindings";
        public const string Com = @"SOFTWARE\Classes\CLSID\" + Id;
        public const string Inproc = Com + @"\InProcServer32";
        public const string Apo = @"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\" + Id;
        public const string Ks = "{233164c8-1b2c-4c7d-bc68-b671687a2567},1";
        public const string Jack = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},8";
        public const string Product = "{b3f8fa53-0004-438e-9003-51a46e139bfc},6";
        public const string Disable = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
        public const string Category = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},0";
        public const string Effect = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6";
        public const string Modes = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},6";
        public const string Efx = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";
        public const string MicrosoftProxy = "{889C03C8-ABAD-4004-BF0A-BC7BB825E166}";
        public const string AnyNode = "{00000000-0000-0000-0000-000000000000}";
        public const string HfpNode = "{DFF21BE3-F70F-11D0-B917-00A0C9223196}";
        // KSNODETYPE_HEADSET can identify BOTH sides of a single HFP filter.
        // It is safe to classify a known capture endpoint, never to bind the filter by this tag.
        public const string HeadsetNode = "{DFF21DE2-F70F-11D0-B917-00A0C9223196}";
        const string Pilot = "{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}";
        const string Name = "Lilt Capture MFX";
        static readonly Node comSpec = new Node {
            [""] = Field.Text(Name), Children = new[] { "InProcServer32" }
        };
        static readonly Node apoSpec = new Node {
            ["FriendlyName"] = Field.Text(Name), ["Copyright"] = Field.Text("Lilt"),
            ["MajorVersion"] = Field.Int(1), ["MinorVersion"] = Field.Int(0), ["Flags"] = Field.Int(15),
            ["MinInputConnections"] = Field.Int(1), ["MaxInputConnections"] = Field.Int(1),
            ["MinOutputConnections"] = Field.Int(1), ["MaxOutputConnections"] = Field.Int(1),
            ["MaxInstances"] = Field.Int(-1), ["NumAPOInterfaces"] = Field.Int(1),
            ["APOInterface0"] = Field.Text("{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}")
        };
        internal static readonly Node fxSpec = new Node {
            [Modes] = new Field(RegistryValueKind.MultiString, new[] {
                "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}", "{98951333-B9CD-48B1-A0A3-FF40682D73F7}",
                "{FC1CFC9B-B9D6-4CFA-B5E0-4BB2166878B2}", "{4780004E-7133-41D8-8C74-660DADD2C0EE}"
            }),
            [Effect] = Field.Text(Id)
        };
        static bool Equal(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
        public static string GuidPart(string endpointId) {
            if (endpointId == null || !endpointId.StartsWith(Prefix, StringComparison.Ordinal)
                || endpointId.Length != Prefix.Length + 38
                || !Guid.TryParseExact(endpointId.Substring(Prefix.Length), "B", out var id) || id == Guid.Empty)
                throw new ArgumentException("Expected the full Windows capture endpoint ID.");
            return id.ToString("B");
        }
        static bool ValidOwner(string sid) =>
            Regex.IsMatch(sid ?? "", @"\AS-1-5-21(?:-[1-9][0-9]{0,9}){4}\z")
            && sid.Split('-').Skip(4).All(x => uint.TryParse(x, out _));
        static bool ValidHash(string hash) => Regex.IsMatch(hash ?? "", @"\A[A-F0-9]{64}\z");
        internal static bool HandsFree(string ks, string association) {
            const RegexOptions opt = RegexOptions.IgnoreCase | RegexOptions.CultureInvariant;
            return ks != null && ks.Length <= 1024 && (Equal(association,HfpNode)||Equal(association,HeadsetNode)) &&
                uint.TryParse(Regex.Match(ks, @"\A\{([0-9]+)\}").Groups[1].Value, out _) &&
                Regex.IsMatch(ks, @"\A\{[0-9]+\}\.\\\\\?\\bthhfenum#bthhfpaudio#[0-9a-f]+(?:&[0-9a-f]+){3}#\{6994ad04-93ef-11d0-a3cc-00a0c9223196\}\\wave\z", opt);
        }
        internal static bool Physical(string ks, string association) {
            if (HandsFree(ks, association)) return true;
            const RegexOptions opt = RegexOptions.IgnoreCase | RegexOptions.CultureInvariant;
            return ks != null && ks.Length <= 1024 &&
                uint.TryParse(Regex.Match(ks, @"\A\{([0-9]+)\}").Groups[1].Value, out _) &&
                Regex.IsMatch(ks, @"\A\{[0-9]+\}\.\\\\\?\\(?:usb|hdaudio|intelaudio)#[^#\\\x00-\x1f]+#[^#\\\x00-\x1f]+#\{6994ad04-93ef-11d0-a3cc-00a0c9223196\}\\[^\\\x00-\x1f]+\z", opt)
                && Regex.IsMatch(association ?? "", @"\A\{dff21(?:be[1-6]|de2)-f70f-11d0-b917-00a0c9223196\}\z", opt);
        }

        // Only writes to two previously ABSENT endpoint values are allowed. Therefore
        // the only valid pre-image for each is "missing". Store that fact explicitly.
        static Node Binding(string owner, string ks, string jack, string hash) => new Node {
            ["Schema"] = Field.Int(1), ["OwnerSid"] = Field.Text(owner),
            ["KsPath"] = Field.Text(ks), ["Association"] = Field.Text(jack), ["ImageSha256"] = Field.Text(hash),
            ["MfxPreviouslyAbsent"] = Field.Int(1), ["ModesPreviouslyAbsent"] = Field.Int(1)
        };

        public static Report Evaluate(IHive hive, string endpointId, string owner, string image,
                                      string sha256, bool restore, bool apply, bool allowDetachedHalo=false, bool adaptive=false) {
            return EvaluateImpl(hive,endpointId,owner,image,sha256,restore,apply,allowDetachedHalo,adaptive,false);
        }
        internal static Report Dedicated(IHive hive,string endpointId,string owner,string sha256,bool restore,bool apply) {
            return EvaluateImpl(hive,endpointId,owner,HeadsetSlot.Image,sha256,restore,apply,false,true,true);
        }
        static Report EvaluateImpl(IHive hive,string endpointId,string owner,string image,string sha256,
            bool restore,bool apply,bool allowDetachedHalo,bool adaptive,bool dedicated) {
            string bindings=dedicated?HeadsetSlot.Bindings:Bindings;
            string comPath=dedicated?HeadsetSlot.Com:Com, inproc=dedicated?HeadsetSlot.Inproc:Inproc, apoPath=dedicated?HeadsetSlot.Apo:Apo;
            var fxValues=dedicated?HeadsetSlot.Fx:fxSpec;
            if (string.IsNullOrEmpty(sha256)) sha256 = null;
            string guid = GuidPart(endpointId);
            string device = Capture + "\\" + guid, fxPath = device + @"\FxProperties", bindingPath = bindings + "\\" + guid;
            var meta = hive.Read(device);
            var props = hive.Read(device + @"\Properties");
            var fx = hive.Read(fxPath);
            var binding = hive.Read(bindingPath);
            var result = new Report { EndpointId = Prefix + guid, Name = props?.Text(Product) ?? "(unknown)" };
            Report Status(string status, string reason) {
                result.Status = status; result.Reason = reason; return result;
            }
            if (restore && binding == null) return Status("Skipped", "NotBound");
            if (meta == null || props == null || fx == null) return Status("Skipped", "MissingEndpointOrFxStore");
            string ks = props.Text(Ks), jack = props.Text(Jack);
            result.HandsFree = HandsFree(ks, jack);
            if (!restore && !meta.Has("DeviceState", Field.Int(1))) return Status("Skipped", "Inactive");
            if (!Physical(ks, jack)) return Status("Skipped", "UnsupportedBusOrJack");
            bool headset=result.HandsFree && Equal(jack,HeadsetNode);
            // Legacy setup does not validate the paired render endpoint.
            if (dedicated && (!headset || !Equal(image,HeadsetSlot.Image) || hive.Read(Bindings+"\\"+guid)!=null))
                return Status("Skipped","HeadsetRegistrationConflict");
            if (headset && !adaptive) return Status("Skipped","HeadsetRequiresEndpointOnly");
            if (!ValidOwner(owner)) return Status("Skipped", "OwnerSidUnsupported");
            if (Equal(fx.Text(Effect), Pilot)) return Status("Skipped", "ProtectedStarPilot");
            bool detached=false;
            if (binding != null) {
                var hash = binding.Text("ImageSha256");
                if (!ValidHash(hash) || !binding.Exact(Binding(owner, ks, jack, hash)))
                    return Status("Skipped", "DifferentOwnerOrDeviceOrSchema");
                // A refresh can make the endpoint builder discard both of our
                // derived MMDevice values. Only the exact trial may detach its
                // remaining owned registration after the native proxy returns.
                detached=restore && allowDetachedHalo && result.HandsFree && result.Name=="花再 Halo Soundbar Hands-Free"
                    && !fx.ContainsKey(Effect) && !fx.ContainsKey(Modes)
                    && Equal(fx.Text(Category),AnyNode) && Equal(fx.Text(Efx),MicrosoftProxy);
                if (!detached && !fxValues.All(x => fx.Has(x.Key, x.Value))) return Status("Skipped", "EndpointEffectsChanged");
                if (!restore && sha256 != null && !Equal(sha256, hash)) return Status("Skipped", "DifferentImage");
                sha256 = hash;
            }
            if (!restore) {
                if (fx.ContainsKey(Disable) && !fx.Has(Disable, Field.Int(0))) return Status("Skipped", "EnhancementsDisabled");
                // The inbox HFP capture stack uses KSNODETYPE_ANY and an
                // endpoint discovery proxy. Keep both values byte-for-byte.
                if (result.HandsFree) {
                    if ((!Equal(fx.Text(Category), AnyNode) && !(!headset && binding != null && Equal(fx.Text(Category), HfpNode)))
                        || !Equal(fx.Text(Efx), MicrosoftProxy))
                        return Status("Skipped", "HandsFreeProxyMismatch");
                } else if (fx.ContainsKey(Category) && !Equal(fx.Text(Category), jack)) return Status("Skipped", "DifferentAssociation");
                if (adaptive && !CaptureLayout.DeviceEffects(props))
                    return Status("Skipped","AlternateEffectSet");
                if (adaptive && !result.HandsFree) {
                    var stop=CaptureLayout.Conflict(fx,binding!=null);
                    if (stop!=null) return Status("Skipped",stop);
                }
                foreach (string key in fx.Keys) {
                    if (adaptive && !result.HandsFree && CaptureLayout.Adjacent(key)) continue;
                    if (result.HandsFree && Equal(key, Efx)) continue;
                    if (Equal(key, Disable) || Equal(key, Category) || (binding != null && fxValues.ContainsKey(key))) continue;
                    return Status("Skipped", key.EndsWith(",100", StringComparison.Ordinal)
                        ? "ExistingEffectPackOrComponent" : "ExistingOrUnknownEffects");
                }
            }

            var server = new Node { [""] = Field.Text(image), ["ThreadingModel"] = Field.Text("Both") };
            string[] bound = hive.Read(bindings)?.Children ?? Array.Empty<string>();
            var com = hive.Read(comPath); var apo = hive.Read(apoPath); var dll = hive.Read(inproc);
            if (dedicated && bound.Any(x=>!Equal(x,guid)))return Status("Skipped","OtherHeadsetBinding");
            if (bound.Length == 0) {
                if (com != null || apo != null || dll != null || binding != null) return Status("Skipped", "UnownedRegistration");
            } else {
                if (com?.Exact(comSpec) != true || apo?.Exact(apoSpec) != true || dll?.Exact(server) != true)
                    return Status("Skipped", "SharedRegistrationChanged");
                if (binding != null && !bound.Any(x => Equal(x, guid))) return Status("Skipped", "IncompleteBinding");
                foreach (string child in bound) {
                    if (!Guid.TryParseExact(child, "B", out var g) || g == Guid.Empty)
                        return Status("Skipped", "UnknownBinding");
                    var sibling = hive.Read(bindings + "\\" + child);
                    if (sibling == null || sibling.Text("OwnerSid") != owner || !ValidHash(sibling.Text("ImageSha256"))
                        || !Physical(sibling.Text("KsPath"), sibling.Text("Association"))
                        || !sibling.Exact(Binding(owner, sibling.Text("KsPath"), sibling.Text("Association"), sibling.Text("ImageSha256"))))
                        return Status("Skipped", "OtherOwnerOrUnknownBinding");
                    if (sha256 != null && sha256 != sibling.Text("ImageSha256")) return Status("Skipped", "DifferentImage");
                }
            }
            if (!restore && binding != null) return Status("Bound", "AudioGraphNotVerified");
            if (!apply) return Status(restore ? "WouldRestore" : "Candidate", restore ? "OwnedEntriesOnly" : result.HandsFree ? "PassiveHandsFreeWithMicrosoftProxy" : "NeedsVerifiedDllAndLiveTest");
            if (restore) {
                if (!detached) hive.Remove(fxPath, fxValues, false);
                hive.Remove(bindingPath, binding, true);
                if (bound.Length == 1) {
                    hive.Remove(apoPath, apoSpec, true);
                    hive.Remove(inproc, server, true);
                    hive.Remove(comPath, new Node { [""] = Field.Text(Name) }, true);
                }
            } else {
                if (!ValidHash(sha256)) throw new ArgumentException("Missing DLL fingerprint.");
                if (bound.Length == 0) {
                    hive.Create(comPath, new Node { [""] = Field.Text(Name) });
                    hive.Create(inproc, server);
                    hive.Create(apoPath, apoSpec);
                }
                hive.Create(bindingPath, Binding(owner, ks, jack, sha256));
                hive.SetNew(fxPath, fxValues);
            }
            return Status(restore ? "Restored" : "Registered", "RefreshAndVerifyAudioGraph");
        }
    }

    // A dedicated one-input registration can coexist with an earlier universal
    // DLL. It owns no interface key, no parent under Capture and no render value.
    public static class HeadsetSlot {
        public const string Id="{11C0744D-97AB-4CF1-8D5D-F83D2CA71C7F}";
        public const string Root=@"SOFTWARE\Lilt\Headset", Bindings=Root+@"\Bindings";
        public const string Com=@"SOFTWARE\Classes\CLSID\"+Id, Inproc=Com+@"\InProcServer32";
        public const string Apo=@"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\"+Id;
        public static readonly string Image=System.IO.Path.Combine(Environment.GetFolderPath(
            Environment.SpecialFolder.ProgramFiles),"Lilt","Audio","LiltHeadset.dll");
        internal static readonly Node Fx=new Node {
            [CapturePlan.Modes]=CapturePlan.fxSpec[CapturePlan.Modes],
            [CapturePlan.Effect]=Field.Text(Id)
        };
        internal static bool MayWrite(string guid,string path,bool create) =>
            path==Com || path==Inproc || path==Apo || path==Root || path==Bindings || path==Bindings+"\\"+guid ||
            (!create && path==CapturePlan.Capture+"\\"+guid+@"\FxProperties");
    }

    // Only inspect neighboring positions. A valid SFX or EFX may coexist with
    // our vacant MFX slot, but its value, mode list and order are immutable.
    public static class CaptureLayout {
        public const string Fx="{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},";
        public const string Processing="{d3993a3f-99c2-4402-b5ec-a92a0367664b},";
        public const string Selected="{c876062a-a276-4ed6-b15b-3962e69007f8},2";
        public const string Current="{c876062a-a276-4ed6-b15b-3962e69007f8},3";
        public static readonly Guid DefaultSet=new Guid("00D5B26C-4D0F-4A83-BB69-C2F12DC5FB10");
        static readonly string[] Neighbors={Fx+5,Fx+7,Fx+13,Fx+15,Processing+5,Processing+7};
        public static bool Adjacent(string name)=>Neighbors.Contains(name,StringComparer.OrdinalIgnoreCase);
        public static bool DeviceEffects(Node props) {
            if (props.ContainsKey(Selected) && (!Guid.TryParseExact(props.Text(Selected),"B",out var chosen) || chosen!=DefaultSet))
                return false;
            if (!props.TryGetValue(Current,out var live)) return true;
            if (live.Kind==RegistryValueKind.String)
                return Guid.TryParseExact(live.Data as string,"B",out var id) && id==DefaultSet;
            // Only recognize the known serialized GUID form. Do not infer a
            // usable effect set by searching arbitrary bytes for an identifier.
            if(live.Kind!=RegistryValueKind.Binary || !(live.Data is byte[] bytes) ||
                bytes.Length!=36 || BitConverter.ToUInt32(bytes,0)!=65 || BitConverter.ToUInt32(bytes,4)!=1)
                return false;
            return new Guid(bytes.Skip(8).Take(16).ToArray())==DefaultSet &&
                BitConverter.ToUInt64(bytes,24)==0 && BitConverter.ToUInt32(bytes,32)==1;
        }
        static bool ValidList(Field f,bool multi,bool effect) {
            string[] items;
            if(multi && f.Kind==RegistryValueKind.MultiString) items=f.Data as string[];
            else if(!multi && f.Kind==RegistryValueKind.String) items=new[]{f.Data as string};
            else return false;
            if(items==null || items.Length==0 || items.Length>32) return false;
            var unique=new HashSet<Guid>();
            foreach(var s in items) {
                if(!Guid.TryParseExact(s,"B",out var id) || id==Guid.Empty || !unique.Add(id)) return false;
                if(effect && (id==new Guid(CapturePlan.Id) || id==new Guid(HeadsetSlot.Id) || id==new Guid("DC3B55CB-B040-45E3-8707-2BC829D7B1F4"))) return false;
            }
            return true;
        }
        public static string Conflict(Node fx,bool owned) {
            if(fx.ContainsKey(Fx+1)||fx.ContainsKey(Fx+2))return "LegacyAudioEffects";
            if(fx.ContainsKey(Fx+14))return "CompositeModeInUse";
            if(!owned && (fx.ContainsKey(CapturePlan.Effect)||fx.ContainsKey(CapturePlan.Modes)))return "ModeInUse";
            foreach(var slot in new[]{5,7}) {
                bool single=fx.TryGetValue(Fx+slot,out var one),multi=fx.TryGetValue(Fx+(slot+8),out var list);
                if(single && multi) return "ConflictingAdjacentEffects";
                if((single&&!ValidList(one,false,true))||(multi&&!ValidList(list,true,true)))return "MalformedAdjacentEffect";
                if(fx.TryGetValue(Processing+slot,out var modes) && ((!single&&!multi)||!ValidList(modes,true,false)))
                    return "MalformedAdjacentModes";
            }
            return null;
        }
        public static string Route(Node fx,bool hfp) {
            if(hfp) return "NativeHfp";
            if(fx==null) return "NoEffectStore";
            if(fx.ContainsKey(Fx+1)||fx.ContainsKey(Fx+2))return "Legacy";
            if(fx.ContainsKey(Fx+14))return "CompositeMfx";
            if(fx.ContainsKey(CapturePlan.Effect))return "OccupiedMfx";
            return fx.Keys.Any(Adjacent) ? "PreserveAdjacentEffects" : "VacantMfx";
        }
    }
}
