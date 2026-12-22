#Requires -Version 7.0
# Research fixture only. Reads Lilt source, builds two pure policy classes,
# and feeds them synthetic metadata. No Windows registry backend, audio API,
# external project, installer, network or elevation is used.
[CmdletBinding()]
param([switch]$Json)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if ('Lilt.Deployment.CapturePlan' -as [type]) { throw 'Use a fresh pwsh -NoProfile process.' }
$dir=Join-Path $PSScriptRoot '..\..\endpoint\driver\universal'
$plan=Get-Content -LiteralPath (Join-Path $dir 'CapturePlan.cs') -Raw -Encoding utf8
$wave=Get-Content -LiteralPath (Join-Path $dir 'HaloWave.cs') -Raw -Encoding utf8
$start=$wave.IndexOf('namespace Lilt.Deployment')
if ($start -lt 0) { throw 'Cannot locate Lilt Wave policy.' }
$source=@'
namespace Lilt.Deployment {
    public sealed class CaptureSurvey : IHive {
        const string Device = "{20000000-0000-4000-8000-000000000001}";
        const string Sample = "{30000000-0000-4000-8000-000000000002}";
        const string Audio = "{6994ad04-93ef-11d0-a3cc-00a0c9223196}";
        const string Pin = "{DFF21BE1-F70F-11D0-B917-00A0C9223196}";
        const string ArrayPin = "{DFF21BE5-F70F-11D0-B917-00A0C9223196}";
        const string FX = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},";
        const string Id = CapturePlan.Prefix + Device;
        const string Key = CapturePlan.Capture + "\\" + Device;
        const string Receiver = "花再 Halo Soundbar Hands-Free";
        const string Hfp = "BTHHFENUM";
        const string Instance = "7&abcdef01&0&02";
        readonly Node device = new Node { ["DeviceState"] = Field.Int(1) };
        readonly Node props = new Node();
        readonly Node fx = new Node();
        readonly Node native = new Node {
            [CapturePlan.Category] = Field.Text(CapturePlan.AnyNode),
            [CapturePlan.Efx] = Field.Text(CapturePlan.MicrosoftProxy)
        };
        readonly string wave = @"SYSTEM\CurrentControlSet\Control\DeviceClasses\" + Audio +
            @"\##?#BTHHFENUM#BthHFPAudio#" + Instance + "#" + Audio + @"\#Wave\Device Parameters\";
        bool existingWave, missingFx;
        public Node Read(string k) {
            if (k == Key) return device;
            if (k == Key + @"\Properties") return props;
            if (k == Key + @"\FxProperties") return missingFx ? null : fx;
            if (k == wave + @"MSFX\0") return native;
            if (existingWave && k == wave + "FX") return new Node { ["Vendor"] = Field.Text(Sample) };
            return null;
        }
        public void Create(string k, Node n) => throw new InvalidOperationException("Unexpected create");
        public void SetNew(string k, Node n) => throw new InvalidOperationException("Unexpected write");
        public void Remove(string k, Node n, bool deleteKey) => throw new InvalidOperationException("Unexpected delete");
        CaptureSurvey(string bus) {
            bool bt = bus == Hfp;
            var pin = bt ? CapturePlan.HfpNode : (bus=="HDAUDIO" || bus=="INTELAUDIO") ? ArrayPin : Pin;
            var spec = bt ? "BthHFPAudio#" + Instance : "synthetic#fixture";
            props[CapturePlan.Product] = Field.Text(bt ? Receiver : "Research fixture");
            props[CapturePlan.Ks] = Field.Text(@"{2}.\\?\" + bus + "#" + spec + "#" + Audio + (bt ? @"\wave" : @"\global"));
            props[CapturePlan.Jack] = Field.Text(pin);
            fx[CapturePlan.Category] = Field.Text(bt ? CapturePlan.AnyNode : pin);
            if (bt) fx[CapturePlan.Efx] = Field.Text(CapturePlan.MicrosoftProxy);
        }
        public sealed class Row {
            public string Scenario {get; set;}
            public string Plan {get; set;}
            public string Reason {get; set;}
            public string WavePolicy {get; set;}
        }
        public static Row[] Run() {
            var rows = new List<Row>();
            void Case(string scenario, string bus, Action<CaptureSurvey> change = null) {
                var h = new CaptureSurvey(bus);
                change?.Invoke(h);
                var r = CapturePlan.Evaluate(h,Id,"S-1-5-21-1-2-3-1001","uninstalled","",false,false);
                if (r.GraphVerified) throw new InvalidOperationException("An offline fixture cannot prove audio delivery");
                var stage = "N/A";
                if (r.HandsFree && r.Status=="Candidate") {
                    try {
                        var endpoint=HaloWave.Resolve(h,Id);
                        stage=endpoint.Active(h) ? "AlreadyPresent" : "Recognized";
                    } catch (IOException) { stage="Rejected"; }
                }
                rows.Add(new Row { Scenario=scenario, Plan=r.Status, Reason=r.Reason, WavePolicy=stage });
            }
            Case("USB clean", "USB");
            Case("HDAUDIO array clean", "HDAUDIO");
            Case("INTELAUDIO array clean", "INTELAUDIO");
            foreach (var pair in new[] { ("Legacy LFX",1), ("Legacy GFX",2), ("OEM SFX",5),
                     ("OEM MFX",6), ("OEM EFX",7), ("Composite SFX",13), ("Composite MFX",14),
                     ("Composite EFX",15) }) {
                Case(pair.Item1,"USB",h => h.fx[FX+pair.Item2] = pair.Item2 < 13
                    ? Field.Text(Sample) : new Field(RegistryValueKind.MultiString,new[] { Sample }));
            }
            Case("FX disabled", "USB", h => h.fx[CapturePlan.Disable]=Field.Int(1));
            Case("FX store absent", "USB", h => h.missingFx=true);
            Case("Inactive USB", "USB", h => h.device["DeviceState"]=Field.Int(4));
            Case("Voice effect pack in FX", "USB", h =>
                h.fx["{9e6136e0-57ab-4949-b57a-3627be142855},100"]=Field.Text("VocaEffectPack"));
            // Hypothetical extra selection metadata alone. This is not a
            // claim that Windows always stores this combination on a real mic.
            Case("Effect selection in Properties only", "USB", h =>
                h.props["{c876062a-a276-4ed6-b15b-3962e69007f8},2"]=Field.Text(Sample));
            Case("Star dedicated effect", "USB", h =>
                h.fx[CapturePlan.Effect]=Field.Text("{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}"));
            Case("Virtual ROOT", "ROOT");
            Case("Bluetooth LE unrecognized", "BTHLEDEVICE");
            Case("HFP Halo reference", Hfp);
            Case("HFP same topology, other product", Hfp, h =>
                h.props[CapturePlan.Product]=Field.Text("Example HFP Headset"));
            Case("HFP cached proxy absent", Hfp, h => h.fx.Remove(CapturePlan.Efx));
            Case("HFP cached proxy changed", Hfp, h => h.fx[CapturePlan.Efx]=Field.Text(Sample));
            Case("HFP native proxy changed", Hfp, h => h.native[CapturePlan.Efx]=Field.Text(Sample));
            Case("HFP vendor Wave values", Hfp, h => h.existingWave=true);
            Case("HFP non-mic pin", Hfp, h =>
                h.props[CapturePlan.Jack]=Field.Text("{DFF21CE1-F70F-11D0-B917-00A0C9223196}"));
            return rows.ToArray();
        }
    }
}
'@
Add-Type -TypeDefinition ("using System.IO;`n" + $plan + [Environment]::NewLine + $wave.Substring($start) + [Environment]::NewLine + $source)
$rows=[Lilt.Deployment.CaptureSurvey]::Run()
if ($Json) { ConvertTo-Json -InputObject $rows -Depth 3 }
else {
    $rows | Format-Table Scenario,Plan,Reason,WavePolicy -AutoSize | Out-String -Width 165
    $eligible=@($rows | Where-Object Plan -eq 'Candidate')
    $stopped=@($eligible | Where-Object WavePolicy -eq 'Rejected')
    "$($rows.Count) synthetic cases. $($eligible.Count) first-stage candidates, $($stopped.Count) rejected by the separate Halo Wave check. No real devices or coverage estimate."
}
