using System;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Collections.Generic;

namespace Lilt.Deployment {
    internal static class InventoryReader {
        internal static DevicePlan[] Scan(IHive h,string owner,string image,string pin,Func<string,DriverIdentity> identify) {
            var plans=new List<DevicePlan>();
            {
                foreach(string key in (h.Read(CapturePlan.Capture)?.Children??Array.Empty<string>()).OrderBy(x=>x,StringComparer.OrdinalIgnoreCase)) {
                    if(!Guid.TryParseExact(key,"B",out var guid) || guid==Guid.Empty)continue;
                    string id=CapturePlan.Prefix+guid.ToString("B");
                    try {
                        if(h.Read(CapturePlan.Capture+"\\"+key)?.Has("DeviceState",Field.Int(1))!=true)continue;
                        var plan=Adaptive.Inspect(h,id,identify(id),owner,image,pin);
                        if(plan.Reason=="ProtectedStarPilot"){plan.State="Pilot";plan.Strategy="Dedicated";}
                        if(plan.Reason=="UnsupportedBusOrJack")plan.Strategy="Unsupported";
                        plans.Add(plan);
                    } catch(Exception) {
                        plans.Add(new DevicePlan {Id=id,Name="麦克风",State="Skipped",Strategy="Unknown",Reason="InventoryUnavailable"});
                    }
                }
            }
            return plans.ToArray();
        }
        internal static string Stamp(DevicePlan[] rows,string owner,string pin) {
            using(var mem=new MemoryStream()) {
                using(var w=new BinaryWriter(mem,Encoding.UTF8,true)) {
                    w.Write(owner);w.Write(pin);w.Write(rows.Length);
                    foreach(var r in rows){
                        w.Write(r.Id);w.Write(r.State);w.Write(r.Strategy);w.Write(r.Fingerprint??"");w.Write(r.CanRemove);
                    }
                }
                // Hash the full serialized plan, even though the stream cursor is at the end.
                using(var digest=SHA256.Create())
                    return BitConverter.ToString(digest.ComputeHash(mem.ToArray())).Replace("-","");
            }
        }
    }
}
