using System;
using System.Runtime.InteropServices;

// Read-only Core Audio probe. The caller verifies the pair's physical PnP parent.
// Only session managers are activated. No IAudioClient or audio stream is created.
public static class LiltTrialAudioState
{
    private const int Render = 0, Capture = 1;

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    private class DeviceEnumerator { }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IDevices
    {
        void EnumAudioEndpoints(int flow, uint mask, out ICollection collection);
        void GetDefaultAudioEndpoint(int flow, int role, out IDevice device);
        void GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IDevice device);
    }

    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ICollection
    {
        void GetCount(out uint count);
        void Item(uint index, out IDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IDevice
    {
        void Activate(ref Guid iid, uint context, IntPtr parameters, out ISessionManager manager);
        void OpenPropertyStore(uint access, out IntPtr store);
        void GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
        void GetState(out uint state);
    }

    [ComImport, Guid("1BE09788-6894-4089-8586-9A2A6C265AC5"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IEndpoint
    {
        void GetDataFlow(out int flow);
    }

    [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ISessionManager
    {
        void GetAudioSessionControl(IntPtr session, uint flags, out IntPtr control);
        void GetSimpleAudioVolume(IntPtr session, uint flags, out IntPtr volume);
        void GetSessionEnumerator(out ISessions sessions);
    }

    [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ISessions
    {
        void GetCount(out int count);
        void GetSession(int index, out ISession session);
    }

    [ComImport, Guid("F4B1A599-7266-4319-A8CA-E70ACB11E8CD"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ISession
    {
        void GetState(out int state);
    }

    // The COM interop layer translates failing HRESULTs into exceptions. Never
    // turn an unknown device or a failed enumeration into an idle result.
    private static void Release(object value)
    {
        if (value != null) Marshal.ReleaseComObject(value);
    }

    private static string CheckedId(IDevice device, int flow)
    {
        ((IEndpoint)device).GetDataFlow(out int actual);
        device.GetState(out uint state);
        device.GetId(out string id);
        if (actual != flow || state != 1 || string.IsNullOrWhiteSpace(id))
            throw new InvalidOperationException("Audio endpoint unavailable or in the wrong direction.");
        return id;
    }

    public static string[] ReadRoleIds()
    {
        var devices = (IDevices)new DeviceEnumerator();
        try
        {
            var ids = new string[6];
            for (int i = 0; i < ids.Length; ++i)
            {
                int flow = i < 3 ? Capture : Render;
                IDevice device = null;
                try
                {
                    devices.GetDefaultAudioEndpoint(flow, i % 3, out device);
                    ids[i] = CheckedId(device, flow);
                }
                finally { Release(device); }
            }
            return ids;
        }
        finally { Release(devices); }
    }

    private static ISessionManager OpenManager(IDevices devices, string id, int flow)
    {
        if (string.IsNullOrWhiteSpace(id)) throw new ArgumentException("Missing audio endpoint ID.");
        IDevice device = null;
        try
        {
            devices.GetDevice(id, out device);
            if (!string.Equals(CheckedId(device, flow), id, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Audio endpoint identity changed.");
            Guid iid = typeof(ISessionManager).GUID;
            device.Activate(ref iid, 23 /* CLSCTX_ALL */, IntPtr.Zero, out ISessionManager manager);
            return manager;
        }
        finally { Release(device); }
    }

    private static bool HasActiveSession(ISessionManager manager)
    {
        ISessions sessions = null;
        try
        {
            manager.GetSessionEnumerator(out sessions);
            sessions.GetCount(out int count);
            if (count < 0) throw new InvalidOperationException("Invalid audio session count.");
            for (int i = 0; i < count; ++i)
            {
                ISession session = null;
                try
                {
                    sessions.GetSession(i, out session);
                    session.GetState(out int state);
                    if (state == 1) return true; // Active, including muted and system sessions.
                    if (state != 0 && state != 2)
                        throw new InvalidOperationException("Unknown audio session state.");
                }
                finally { Release(session); }
            }
            return false;
        }
        finally { Release(sessions); }
    }

    public static uint CaptureState(string id)
    {
        var devices = (IDevices)new DeviceEnumerator();
        IDevice device = null;
        try
        {
            devices.GetDevice(id, out device);
            ((IEndpoint)device).GetDataFlow(out int flow);
            device.GetId(out string actual);
            if (flow != Capture || !string.Equals(id, actual, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Capture identity changed.");
            device.GetState(out uint state);
            return state;
        }
        finally { Release(device); Release(devices); }
    }

    public static bool AllCaptureIdle(string required, bool allowUnregisteredTarget = false)
    {
        var devices = (IDevices)new DeviceEnumerator();
        ICollection endpoints = null;
        try
        {
            devices.EnumAudioEndpoints(Capture, 1, out endpoints);
            endpoints.GetCount(out uint count);
            bool found = false;
            for (uint i = 0; i < count; i++)
            {
                IDevice device = null;
                ISessionManager manager = null;
                try
                {
                    endpoints.Item(i, out device);
                    var id = CheckedId(device, Capture);
                    found |= string.Equals(id, required, StringComparison.OrdinalIgnoreCase);
                    try {
                        manager = OpenManager(devices, id, Capture);
                        if (HasActiveSession(manager)) return false;
                    }
                    catch (COMException e) when (allowUnregisteredTarget &&
                        e.HResult == unchecked((int)0x80040154) &&
                        string.Equals(id, required, StringComparison.OrdinalIgnoreCase))
                    {
                        // Recovery only. A removed APO is still cached by this
                        // one endpoint. No stream can be activated in this state.
                        continue;
                    }
                }
                finally { Release(manager); Release(device); }
            }
            return found;
        }
        finally { Release(endpoints); Release(devices); }
    }

    public static bool IsCaptureIdle(string captureId)
    {
        var devices = (IDevices)new DeviceEnumerator();
        ISessionManager capture = null;
        try
        {
            capture = OpenManager(devices, captureId, Capture);
            return !HasActiveSession(capture);
        }
        finally { Release(capture); Release(devices); }
    }

    public static bool IsIdle(string captureId, string renderId)
    {
        var devices = (IDevices)new DeviceEnumerator();
        ISessionManager capture = null, render = null;
        try
        {
            capture = OpenManager(devices, captureId, Capture);
            render = OpenManager(devices, renderId, Render);
            // Core Audio has no atomic two-device snapshot. Re-enumerate in
            // reverse order to narrow the race. This is a check, not a lock.
            bool busy = HasActiveSession(capture) | HasActiveSession(render);
            return !busy && !(HasActiveSession(render) | HasActiveSession(capture));
        }
        finally
        {
            Release(render);
            Release(capture);
            Release(devices);
        }
    }
}
