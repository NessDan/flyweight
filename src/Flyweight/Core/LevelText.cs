using System.Collections.Generic;

namespace Flyweight.Core
{
    /// <summary>How levels are described to the user.</summary>
    public static class LevelText
    {
        /// <summary>A few words for a preset's card.</summary>
        public static string Caption(LevelSettings settings)
        {
            bool muted = settings.AudioKbps == LevelSettings.AudioRemove;
            if (settings.TargetSizeMb > 0)
            {
                return muted ? $"Under {settings.TargetSizeMb} MB, no audio" : $"Under {settings.TargetSizeMb} MB";
            }

            bool hasFps = settings.MaxFps > 0;
            string text = settings.MaxShortSide > 0
                ? (hasFps || muted ? $"{settings.MaxShortSide}p" : $"Up to {settings.MaxShortSide}p")
                : "Full resolution";
            if (hasFps) text += $", {settings.MaxFps} fps";
            if (muted) text += ", no audio";
            return text;
        }

        public static string LevelName(LevelId level)
        {
            switch (level)
            {
                case LevelId.Light: return "Light";
                case LevelId.Balanced: return "Balanced";
                default: return "Maximum";
            }
        }

        public static string CardTitle(LevelId level, LevelSettings settings)
        {
            string name = LevelName(level);
            return settings.SameAs(Presets.Default(level)) ? name : name + " · custom";
        }

        public static string CardCaption(LevelId level, LevelSettings settings)
        {
            var def = Presets.Default(level);
            string caption = Caption(settings);
            if (settings.SameAs(def) || caption != Caption(def)) return caption;

            var extras = new List<string>();
            if (settings.Codec != def.Codec) extras.Add(CodecName(settings.Codec));
            if (settings.Encoder == EncoderChoice.Cpu) extras.Add("processor");
            if (settings.AudioKbps != def.AudioKbps && settings.AudioKbps != LevelSettings.AudioRemove)
            {
                extras.Add(settings.AudioKbps == LevelSettings.AudioKeep ? "original audio" : $"{settings.AudioKbps} kbps audio");
            }
            if (settings.Quality != Presets.DefaultQuality(settings.Codec)) extras.Add($"quality {settings.Quality}");
            if (!string.IsNullOrWhiteSpace(settings.ExtraArgs)) extras.Add("extra options");

            return extras.Count > 0 ? caption + " · " + string.Join(", ", extras) : caption;
        }

        public static string MenuLabel(LevelId level, LevelSettings settings)
        {
            string name = LevelName(level);
            string caption = CardCaption(level, settings);
            string detail = char.ToLowerInvariant(caption[0]) + caption.Substring(1);
            return settings.SameAs(Presets.Default(level))
                ? $"{name} ({detail})"
                : $"{name} (custom: {detail})";
        }

        public static string Summary(LevelId level, LevelSettings settings)
        {
            if (settings.SameAs(Presets.Default(level)))
            {
                switch (level)
                {
                    case LevelId.Light: return "Keeps the full resolution and frame rate, and still shrinks the file a lot.";
                    case LevelId.Balanced: return "Keeps the frame rate, and brings anything larger down to 1080p.";
                    default: return "The smallest files: brings video down to 720p at 30 fps.";
                }
            }

            return "Custom: " + Describe(settings);
        }

        /// <summary>Exactly what these settings will do.</summary>
        public static string Describe(LevelSettings settings)
        {
            var parts = new List<string> { CodecName(settings.Codec) };
            parts.Add(settings.MaxShortSide > 0 ? $"up to {settings.MaxShortSide}p" : "full resolution");
            if (settings.MaxFps > 0) parts.Add($"{settings.MaxFps} fps");
            parts.Add(settings.AudioKbps == LevelSettings.AudioRemove ? "no audio"
                : settings.AudioKbps == LevelSettings.AudioKeep ? "original audio"
                : $"{settings.AudioKbps} kbps audio");
            if (settings.TargetSizeMb > 0) parts.Add($"under {settings.TargetSizeMb} MB");
            if (settings.Encoder == EncoderChoice.Cpu) parts.Add("on the processor");

            return string.Join(" · ", parts);
        }

        private static string CodecName(VideoCodec codec)
        {
            switch (codec)
            {
                case VideoCodec.H264: return "H.264";
                case VideoCodec.Hevc: return "H.265";
                default: return "AV1";
            }
        }
    }
}
