// Build-host-only bindings. Neither this helper nor any custom action is
// installed. The cabinet is streamed directly into the Windows Installer DB.
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;

namespace Lilt.Build
{
    public sealed class OfflineMsi : IDisposable
    {
        const string Msi = "msi.dll";
        [DllImport(Msi, CharSet = CharSet.Unicode)] static extern uint MsiOpenDatabase(string path, IntPtr mode, out uint db);
        [DllImport(Msi, CharSet = CharSet.Unicode)] static extern uint MsiDatabaseImport(uint db, string folder, string file);
        [DllImport(Msi, CharSet = CharSet.Unicode)] static extern uint MsiGetSummaryInformation(uint db, string path, uint count, out uint info);
        [DllImport(Msi, CharSet = CharSet.Unicode)] static extern uint MsiSummaryInfoSetProperty(uint info, uint key, uint type, int number, IntPtr timestamp, string text);
        [DllImport(Msi)] static extern uint MsiSummaryInfoPersist(uint info);
        [DllImport(Msi, CharSet = CharSet.Unicode)] static extern uint MsiDatabaseOpenView(uint db, string sql, out uint view);
        [DllImport(Msi)] static extern uint MsiCreateRecord(uint fields);
        [DllImport(Msi, CharSet = CharSet.Unicode)] static extern uint MsiRecordSetStream(uint record, uint index, string path);
        [DllImport(Msi)] static extern uint MsiViewExecute(uint view, uint record);
        [DllImport(Msi)] static extern uint MsiViewFetch(uint view, out uint record);
        [DllImport(Msi)] static extern uint MsiRecordReadStream(uint record, uint index, byte[] data, ref uint count);
        [DllImport(Msi)] static extern uint MsiDatabaseCommit(uint db);
        [DllImport(Msi)] static extern uint MsiCloseHandle(uint handle);
        [DllImport(Msi, CharSet = CharSet.Unicode)] public static extern int MsiQueryProductState(string product);
        uint db;
        static void Check(uint status)
        {
            if (status != 0) throw new Win32Exception((int)status);
        }
        public OfflineMsi(string file, bool create)
        {
            if (create && File.Exists(file)) throw new IOException("Refusing to overwrite a package.");
            Check(MsiOpenDatabase(file, create ? new IntPtr(3) : IntPtr.Zero, out db));
        }
        public void Import(string path)
        {
            Check(MsiDatabaseImport(db, Path.GetDirectoryName(path), Path.GetFileName(path)));
        }
        public void Save(string cabPath)
        {
            uint info = 0, view = 0, record = 0;
            try {
                Check(MsiGetSummaryInformation(db, null, 12, out info));
                Check(MsiSummaryInfoSetProperty(info, 1, 2, 936, IntPtr.Zero, null));
                Check(MsiSummaryInfoSetProperty(info, 2, 30, 0, IntPtr.Zero, "Installation Database"));
                Check(MsiSummaryInfoSetProperty(info, 3, 30, 0, IntPtr.Zero, "zhiyin for Windows"));
                Check(MsiSummaryInfoSetProperty(info, 4, 30, 0, IntPtr.Zero, "zhiyin"));
                Check(MsiSummaryInfoSetProperty(info, 7, 30, 0, IntPtr.Zero, "x64;2052"));
                Check(MsiSummaryInfoSetProperty(info, 9, 30, 0, IntPtr.Zero, Guid.NewGuid().ToString("B").ToUpperInvariant()));
                Check(MsiSummaryInfoSetProperty(info, 14, 3, 500, IntPtr.Zero, null));
                // Compressed, long filenames, no elevation required.
                Check(MsiSummaryInfoSetProperty(info, 15, 3, 10, IntPtr.Zero, null));
                Check(MsiSummaryInfoSetProperty(info, 19, 3, 2, IntPtr.Zero, null));
                Check(MsiSummaryInfoPersist(info));
                Check(MsiDatabaseOpenView(db, "INSERT INTO `_Streams` (`Name`, `Data`) VALUES ('engine.cab', ?)", out view));
                record = MsiCreateRecord(1);
                Check(MsiRecordSetStream(record, 1, cabPath));
                Check(MsiViewExecute(view, record));
                Check(MsiDatabaseCommit(db));
            } finally {
                MsiCloseHandle(record); MsiCloseHandle(view); MsiCloseHandle(info);
            }
        }
        public void ExtractCabinet(string destination)
        {
            uint view = 0, record = 0;
            try {
                Check(MsiDatabaseOpenView(db, "SELECT `Data` FROM `_Streams` WHERE `Name`='engine.cab'", out view));
                Check(MsiViewExecute(view, 0));
                Check(MsiViewFetch(view, out record));
                var bytes = new byte[1024 * 1024];
                using (var writer = new FileStream(destination, FileMode.CreateNew, FileAccess.Write)) {
                    for (;;) {
                        uint size = (uint)bytes.Length;
                        Check(MsiRecordReadStream(record, 1, bytes, ref size));
                        if (size == 0) break;
                        writer.Write(bytes, 0, (int)size);
                    }
                }
            } finally {
                MsiCloseHandle(record); MsiCloseHandle(view);
            }
        }
        public void Dispose()
        {
            if (db != 0) MsiCloseHandle(db);
            db = 0;
        }
    }
}
