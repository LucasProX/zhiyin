// Single-user, single-device experiment for systems that return 6801 on
// RegOpenKeyTransactedW. Empty keys and each value have independent inverses.
// This is compensating recovery, not power-loss atomicity.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
namespace Lilt.Deployment {
    public sealed class TrialJournal : IHive, IDisposable {
        readonly IHive inner;
        readonly Stack<Action> undo = new Stack<Action>();
        readonly HashSet<string> foreign = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        bool closed;
        bool Owned(string path) => !foreign.Any(root => path.Equals(root,StringComparison.OrdinalIgnoreCase)
            || path.StartsWith(root + @"\",StringComparison.OrdinalIgnoreCase));
        public TrialJournal(IHive inner) { this.inner = inner; }
        public Node Read(string path) {
            if (closed) throw new ObjectDisposedException(nameof(TrialJournal));
            return inner.Read(path);
        }
        public void CheckAncestors(bool createMissing) {
            foreach (var path in new[] { @"SOFTWARE\Lilt", @"SOFTWARE\Lilt\Capture", CapturePlan.Bindings }) {
                if (Read(path) != null) continue;
                if (!createMissing) throw new IOException("Missing binding root.");
                Create(path, new Node());
            }
        }
        public void Create(string path, Node fields) {
            if (Read(path)!=null) throw new IOException("Unexpected existing key.");
            inner.Create(path, new Node());
            undo.Push(() => UndoCreate(path));
            SetNew(path,fields);
        }
        public void SetNew(string path, Node fields) {
            foreach (var pair in fields) {
                var before=Read(path);
                if (before==null || before.ContainsKey(pair.Key)) throw new IOException("Cannot overwrite a registry value.");
                var one = new Node { [pair.Key] = pair.Value };
                try { inner.SetNew(path,one); }
                finally {
                    if (Read(path)?.Has(pair.Key,pair.Value) == true)
                        undo.Push(() => UndoNewValue(path,one,pair.Key,pair.Value));
                }
                if (Read(path)?.Has(pair.Key,pair.Value) != true) throw new IOException("Value not committed.");
            }
        }
        public void Remove(string path, Node fields, bool deleteKey) {
            var before=Read(path);
            if (before == null || (deleteKey && !before.Exact(fields))) throw new IOException("Unrecognized key on restore.");
            // Unlink the MFX before touching its mode list or class registration.
            foreach(var pair in fields.OrderBy(x => x.Key == CapturePlan.Effect ? 0 : 1)) {
                if (Read(path)?.Has(pair.Key,pair.Value) != true) throw new IOException("Changed value on restore.");
                var one = new Node { [pair.Key] = pair.Value };
                try { inner.Remove(path,one,false); }
                finally {
                    if (Read(path)?.ContainsKey(pair.Key)==false)
                        undo.Push(() => UndoRemoval(path,one,pair.Key,pair.Value));
                }
                if (Read(path)?.ContainsKey(pair.Key)!=false) throw new IOException("Removal not committed.");
            }
            if (deleteKey) {
                inner.Remove(path,new Node(),true);
                undo.Push(()=>UndoDelete(path));
            }
        }
        // Recovery can itself hit a transient failure after a write took
        // effect. Retry only a still-owned inverse. Never replace foreign data.
        void UndoNewValue(string path,Node one,string name,Field field) {
            if(!Owned(path))throw new IOException("Registry key is no longer owned by this operation.");
            var live=inner.Read(path);
            if(live==null || !live.ContainsKey(name))return;
            if(!live.Has(name,field))throw new IOException("A new value was modified during recovery.");
            inner.Remove(path,one,false);
        }
        void UndoRemoval(string path,Node one,string name,Field field) {
            if(!Owned(path))throw new IOException("Registry key is no longer owned by this operation.");
            var live=inner.Read(path);
            if(live==null) throw new IOException("A key disappeared during recovery.");
            if(live.Has(name,field))return;
            if(live.ContainsKey(name))throw new IOException("Recovery would overwrite an external value.");
            inner.SetNew(path,one);
        }
        void UndoCreate(string path) {
            if(!Owned(path))throw new IOException("Registry key is no longer owned by this operation.");
            var live=inner.Read(path);
            if(live==null)return;
            if(!live.Exact(new Node()))throw new IOException("Recovery would delete a nonempty key.");
            inner.Remove(path,new Node(),true);
        }
        void UndoDelete(string path) {
            if(!Owned(path))throw new IOException("Registry key is no longer owned by this operation.");
            var live=inner.Read(path);
            if(live==null){inner.Create(path,new Node());return;}
            // A concurrent creator is not owned by this journal. Do not write into it.
            foreign.Add(path);
            throw new IOException("An external key appeared during recovery.");
        }
        public void Commit() {
            if (closed) throw new ObjectDisposedException(nameof(TrialJournal));
            undo.Clear();
            closed=true;
        }
        public void Dispose() {
            if (closed) return;
            var errors=new List<Exception>();
            while(undo.Count>0) {
                var action=undo.Pop();
                try { action(); }
                catch(IOException) {
                    try { action(); } catch(Exception retry) { errors.Add(retry); }
                } catch(Exception e) { errors.Add(e); }
            }
            closed=true;
            if (errors.Count!=0) throw new AggregateException("Rollback could not safely restore all entries.",errors);
        }
    }
}
