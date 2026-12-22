// Reuse the same two restricted journals as installation. Both remain open
// until the Wave association, registration and all empty roots are verified.
// This policy performs no PnP, filesystem, trust or audio operations.
using System;
using System.IO;

namespace Lilt.Deployment {
    public static class HaloRestore {
        const string Top = @"SOFTWARE\Lilt";
        const string Capture = Top + @"\Capture";
        static void OnlyChild(IHive hive, string path, string name) {
            if (hive.Read(path)?.Exact(new Node { Children = new[] {name} }) != true)
                throw new IOException("Additional binding or unexpected registry contents. No shared removal.");
        }
        public static string Inspect(IHive hive, HaloWave target, string owner, string image, string hash) {
            if (string.IsNullOrEmpty(image) || string.IsNullOrEmpty(hash))
                throw new ArgumentException("A verified trial image and receipt are required.");
            var id = target.EndpointId;
            bool live = target.Active(hive);
            var state = CapturePlan.Evaluate(hive, id, owner, image, hash, false, false);
            var fx = hive.Read(target.EndpointFx);
            if (!state.HandsFree || state.Name != "花再 Halo Soundbar Hands-Free" ||
                !string.Equals(fx?.Text(CapturePlan.Category), CapturePlan.AnyNode, StringComparison.OrdinalIgnoreCase) ||
                !string.Equals(fx?.Text(CapturePlan.Efx), CapturePlan.MicrosoftProxy, StringComparison.OrdinalIgnoreCase))
                throw new IOException("The original Halo microphone or Microsoft proxy changed.");
            if (!live) {
                if (state.Status != "Candidate" || hive.Read(Top) != null || hive.Read(Capture) != null ||
                    hive.Read(CapturePlan.Bindings) != null || hive.Read(CapturePlan.Com) != null ||
                    hive.Read(CapturePlan.Apo) != null || hive.Read(CapturePlan.Inproc) != null)
                    throw new IOException("Mixed Wave and capture registration. Manual inspection required.");
                return "Detached";
            }
            OnlyChild(hive, Top, "Capture");
            OnlyChild(hive, Capture, "Bindings");
            OnlyChild(hive, CapturePlan.Bindings, CapturePlan.GuidPart(id));
            if (state.Status != "Bound" ||
                CapturePlan.Evaluate(hive, id, owner, image, hash, true, false).Status != "WouldRestore")
                throw new IOException("The exact local binding could not be verified.");
            return "Installed";
        }
        public static void Detach(TrialJournal wave, TrialJournal capture, HaloWave target,
                                  string owner, string image, string hash) {
            if (Inspect(capture, target, owner, image, hash) != "Installed")
                throw new IOException("Nothing to detach.");
            capture.CheckAncestors(false);
            target.Restore(wave);
            var result = CapturePlan.Evaluate(capture, target.EndpointId, owner, image, hash, true, true);
            if (result.Status != "Restored") throw new IOException("Changed capture registration.");
            foreach (string root in new[] { CapturePlan.Bindings, Capture, Top })
                capture.Remove(root, new Node(), true);
            if (Inspect(capture, target, owner, image, hash) != "Detached")
                throw new IOException("Failed to verify the native configuration.");
            capture.Commit();
            wave.Commit();
        }
    }
}
