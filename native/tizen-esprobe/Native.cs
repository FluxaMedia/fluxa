using System;
using System.Runtime.InteropServices;

namespace EsProbe
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct EsPacket
    {
        public int Type;
        public IntPtr Buffer;
        public uint BufferSize;
        public ulong Pts;
        public ulong Duration;
        public IntPtr MatroskaColor;
        public uint Hdr10pSize;
        public IntPtr Hdr10p;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct VideoStreamInfo
    {
        public IntPtr CodecData;
        public uint CodecDataLength;
        public int Mime;
        public uint Width;
        public uint Height;
        public uint MaxWidth;
        public uint MaxHeight;
        public uint FpsNum;
        public uint FpsDen;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct AudioStreamInfo
    {
        public IntPtr CodecData;
        public uint CodecDataLength;
        public int Mime;
        public uint Bitrate;
        public uint Channels;
        public uint SampleRate;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct DecodedPacket
    {
        public ulong Pts;
        public ulong Duration;
        public IntPtr Surface;
        public IntPtr Private;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct TbmPlane
    {
        public IntPtr Ptr;
        public uint Size;
        public uint Offset;
        public uint Stride;
        public IntPtr Reserved1;
        public IntPtr Reserved2;
        public IntPtr Reserved3;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct TbmInfo
    {
        public uint Width;
        public uint Height;
        public uint Format;
        public uint Bpp;
        public uint Size;
        public uint NumPlanes;
        public TbmPlane P0;
        public TbmPlane P1;
        public TbmPlane P2;
        public TbmPlane P3;
        public IntPtr Reserved4;
        public IntPtr Reserved5;
        public IntPtr Reserved6;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct Rational
    {
        public int Num;
        public int Den;
    }

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void VoidCb(IntPtr user);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void IntCb(int value, IntPtr user);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void BufferCb(int type, int status, IntPtr user);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void BoolCb([MarshalAs(UnmanagedType.U1)] bool ok, IntPtr user);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void DecodedCb(IntPtr packet, IntPtr user);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void DroppedCb(ulong count, IntPtr user);

    internal static class Es
    {
        private const string Lib = "libesplusplayer.so";

        public const int StreamAudio = 0;
        public const int StreamVideo = 1;
        public const int MimeH264 = 2;
        public const int MimeHevc = 3;
        public const int DisplayNone = 0;
        public const int SubmitNotPrepared = 0;
        public const int SubmitFull = 3;
        public const int SubmitSuccess = 4;

        [DllImport(Lib)] public static extern int get_size_of_esplusplayer_es_packet();
        [DllImport(Lib)] public static extern int get_size_of_esplusplayer_video_stream_info();
        [DllImport(Lib)] public static extern IntPtr esplusplayer_create();
        [DllImport(Lib)] public static extern int esplusplayer_destroy(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_open(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_close(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_prepare_async(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_start(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_stop(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_get_state(IntPtr h);
        [DllImport(Lib)] public static extern int esplusplayer_get_playing_time(IntPtr h, out ulong ms);
        [DllImport(Lib)] public static extern int esplusplayer_set_display(IntPtr h, int type, IntPtr obj);
        [DllImport(Lib)] public static extern int esplusplayer_set_ecore_display(IntPtr h, int type, IntPtr window, int x, int y, int w, int hgt);
        [DllImport(Lib)] public static extern int esplusplayer_set_display_mode(IntPtr h, int mode);
        [DllImport(Lib)] public static extern int esplusplayer_set_display_visible(IntPtr h, [MarshalAs(UnmanagedType.U1)] bool visible);
        [DllImport(Lib)] public static extern int esplusplayer_set_video_stream_info(IntPtr h, ref VideoStreamInfo info);
        [DllImport(Lib)] public static extern int esplusplayer_set_audio_stream_info(IntPtr h, ref AudioStreamInfo info);
        [DllImport(Lib)] public static extern int esplusplayer_submit_packet(IntPtr h, ref EsPacket packet);
        [DllImport(Lib)] public static extern int esplusplayer_submit_eos_packet(IntPtr h, int type);
        [DllImport(Lib)] public static extern int esplusplayer_set_video_frame_buffer_type(IntPtr h, int type);
        [DllImport(Lib)] public static extern int esplusplayer_decoded_buffer_destroy(IntPtr h, IntPtr packet);
        [DllImport(Lib)] public static extern int esplusplayer_set_low_latency_mode(IntPtr h, int mode);
        [DllImport(Lib)] public static extern int esplusplayer_set_video_frame_buffer_scale_resolution(IntPtr h, uint width, uint height);
        [DllImport(Lib)] public static extern int esplusplayer_set_decoded_video_frame_rate(IntPtr h, Rational rate);
        [DllImport(Lib)] public static extern int esplusplayer_set_render_time_offset(IntPtr h, int type, long offset);
        [DllImport(Lib)] public static extern int esplusplayer_set_video_codec_type(IntPtr h, int type);
        [DllImport(Lib)] public static extern int esplusplayer_set_video_frame_dropped_cb(IntPtr h, DroppedCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_playback_rate(IntPtr h, double rate, [MarshalAs(UnmanagedType.U1)] bool mute);
        [DllImport(Lib)] public static extern int esplusplayer_set_error_cb(IntPtr h, IntCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_buffer_status_cb(IntPtr h, BufferCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_eos_cb(IntPtr h, VoidCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_resource_conflicted_cb(IntPtr h, VoidCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_ready_to_prepare_cb(IntPtr h, IntCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_prepare_async_done_cb(IntPtr h, BoolCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_first_video_decoding_done_cb(IntPtr h, VoidCb cb, IntPtr user);
        [DllImport(Lib)] public static extern int esplusplayer_set_media_packet_video_decoded_cb(IntPtr h, DecodedCb cb, IntPtr user);
    }

    internal static class Tbm
    {
        private const string Lib = "libtbm.so.1";

        public const int OptionRead = 1;

        [DllImport(Lib)] public static extern int tbm_surface_get_info(IntPtr surface, IntPtr info);
        [DllImport(Lib)] public static extern int tbm_surface_map(IntPtr surface, int opt, IntPtr info);

        public static int GetInfo(IntPtr surface, out TbmInfo info) => Call(b => tbm_surface_get_info(surface, b), out info);

        public static int Map(IntPtr surface, out TbmInfo info) => Call(b => tbm_surface_map(surface, OptionRead, b), out info);

        private static int Call(Func<IntPtr, int> f, out TbmInfo info)
        {
            IntPtr buf = Marshal.AllocHGlobal(1024);
            try
            {
                for (int i = 0; i < 1024; i += 4) Marshal.WriteInt32(buf, i, 0);
                int r = f(buf);
                info = Marshal.PtrToStructure<TbmInfo>(buf);
                return r;
            }
            finally
            {
                Marshal.FreeHGlobal(buf);
            }
        }
        [DllImport(Lib)] public static extern int tbm_surface_unmap(IntPtr surface);
        [DllImport(Lib)] public static extern int tbm_surface_internal_get_num_bos(IntPtr surface);
        [DllImport(Lib)] public static extern IntPtr tbm_surface_internal_get_bo(IntPtr surface, int idx);
        [DllImport(Lib)] public static extern int tbm_surface_internal_get_plane_bo_idx(IntPtr surface, int plane);
        [DllImport(Lib)] public static extern int tbm_surface_internal_get_plane_data(IntPtr surface, int plane, out uint size, out uint offset, out uint pitch);
        [DllImport(Lib)] public static extern int tbm_bo_export_fd(IntPtr bo);
        [DllImport(Lib)] public static extern IntPtr tbm_bufmgr_init(int fd);
        [DllImport(Lib)] public static extern IntPtr tbm_bo_import_fd(IntPtr bufmgr, int fd);
        [DllImport(Lib)] public static extern IntPtr tbm_surface_internal_create_with_bos(IntPtr info, IntPtr[] bos, int num);
        [DllImport(Lib)] public static extern int tbm_surface_destroy(IntPtr surface);
        [DllImport(Lib)] public static extern int tbm_bo_size(IntPtr bo);
        [DllImport("libc.so.6")] public static extern int close(int fd);
    }
}
