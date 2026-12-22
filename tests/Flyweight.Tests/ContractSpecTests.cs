using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using Flyweight.Core;
using Xunit;

namespace Flyweight.Tests
{
    /// <summary>
    /// Verifies Windows Flyweight.Core against spec/contracts.json — the same contract fixture suite
    /// run by the native macOS (Swift) and Linux (Rust) test suites so all three stay locked in step.
    /// </summary>
    public sealed class ContractSpecTests
    {
        private static readonly SpecRoot Spec = LoadSpec();

        private static SpecRoot LoadSpec()
        {
            string dir = AppContext.BaseDirectory;
            while (dir != null)
            {
                string candidate = Path.Combine(dir, "spec", "contracts.json");
                if (File.Exists(candidate))
                {
                    using (var stream = File.OpenRead(candidate))
                    {
                        var serializer = new DataContractJsonSerializer(typeof(SpecRoot));
                        return (SpecRoot)serializer.ReadObject(stream);
                    }
                }
                dir = Path.GetDirectoryName(dir);
            }
            throw new FileNotFoundException("Could not find spec/contracts.json above " + AppContext.BaseDirectory);
        }

        [Fact]
        public void Presets_match_contract()
        {
            AssertSame(Spec.Presets.Defaults.Light.ToSettings(), Presets.Default(LevelId.Light));
            AssertSame(Spec.Presets.Defaults.Balanced.ToSettings(), Presets.Default(LevelId.Balanced));
            AssertSame(Spec.Presets.Defaults.Maximum.ToSettings(), Presets.Default(LevelId.Maximum));

            Assert.Equal(Spec.Presets.DefaultQuality.H264, Presets.DefaultQuality(VideoCodec.H264));
            Assert.Equal(Spec.Presets.DefaultQuality.Hevc, Presets.DefaultQuality(VideoCodec.Hevc));
            Assert.Equal(Spec.Presets.DefaultQuality.Av1, Presets.DefaultQuality(VideoCodec.Av1));

            foreach (var c in Spec.Presets.CpuCrf)
            {
                Assert.Equal(c.Expected, Presets.CpuCrf(ParseCodec(c.Codec), c.Quality));
            }

            foreach (var c in Spec.Presets.RetiredDefaults)
            {
                Assert.Equal(c.Expected, Presets.IsRetiredDefault(ParseLevel(c.Level), c.Settings.ToSettings()));
            }

            foreach (var c in Spec.Presets.LevelText)
            {
                var level = ParseLevel(c.Level);
                var settings = c.Settings.ToSettings();
                Assert.Equal(c.Caption, LevelText.Caption(settings));
                Assert.Equal(c.CardTitle, LevelText.CardTitle(level, settings));
                Assert.Equal(c.CardCaption, LevelText.CardCaption(level, settings));
                Assert.Equal(c.MenuLabel, LevelText.MenuLabel(level, settings));
                Assert.Equal(c.Summary, LevelText.Summary(level, settings));
                Assert.Equal(c.Describe, LevelText.Describe(settings));
            }
        }

        [Fact]
        public void MediaInfo_matches_contract()
        {
            foreach (var c in Spec.MediaInfo)
            {
                var info = MediaInfo.Parse(c.FFprobeJson);
                Assert.Equal(c.Expected.HasVideo, info.Video != null);
                Assert.Equal(c.Expected.VideoIndex, info.Video.Index);
                Assert.Equal(c.Expected.DisplayWidth, info.Video.DisplayWidth);
                Assert.Equal(c.Expected.DisplayHeight, info.Video.DisplayHeight);
                Assert.Equal(c.Expected.ShownAspect, info.Video.ShownAspect, 6);
                Assert.Equal(c.Expected.Fps, info.Video.Fps, 6);
                Assert.Equal(c.Expected.IsHdr, info.Video.IsHdr);
                Assert.Equal(c.Expected.IsHighBitDepth, info.Video.IsHighBitDepth);
                Assert.Equal(c.Expected.IsFullRange, info.Video.IsFullRange);
                Assert.Equal(c.Expected.IsInterlaced, info.Video.IsInterlaced);
                Assert.Equal(c.Expected.HasKeyframeIndex, info.HasKeyframeIndex);
                Assert.Equal(c.Expected.DurationSeconds, info.DurationSeconds, 6);
                Assert.Equal(c.Expected.StartSeconds, info.StartSeconds, 6);
                Assert.Equal(c.Expected.PictureSeconds, info.PictureSeconds, 6);
                Assert.Equal(c.Expected.AudioCount, info.Audio.Count);
                Assert.Equal(c.Expected.TextSubtitleIndexes, info.TextSubtitleIndexes);
            }
        }

        [Fact]
        public void CommandBuilder_matches_contract()
        {
            foreach (var c in Spec.CommandBuilder)
            {
                var media = c.Media.ToMediaInfo();
                var settings = c.Settings.ToSettings();
                var encoder = ParseEncoderKind(c.Encoder);
                var trim = c.Trim == null ? null : new TrimRange(c.Trim.Start, c.Trim.End);
                var crop = c.Crop == null ? null : new CropArea(c.Crop.Left, c.Crop.Top, c.Crop.Right, c.Crop.Bottom);

                var actual = CommandBuilder.Build(c.Input, c.Output, media, settings, encoder, c.CpuThreads, c.TargetScale, trim, crop);
                Assert.True(c.ExpectedArgs.SequenceEqual(actual),
                    $"Case '{c.Name}' mismatch:\nExpected: {string.Join(" ", c.ExpectedArgs)}\nActual:   {string.Join(" ", actual)}");
            }
        }

        [Fact]
        public void CropArea_matches_contract()
        {
            foreach (var c in Spec.CropArea)
            {
                var crop = new CropArea(c.Left, c.Top, c.Right, c.Bottom);
                var kept = crop.In(c.Width, c.Height);
                if (c.Expected == null)
                {
                    Assert.Null(kept);
                }
                else
                {
                    Assert.NotNull(kept);
                    Assert.Equal((c.Expected.X, c.Expected.Y, c.Expected.Width, c.Expected.Height), kept.Value);
                }
                Assert.Equal(c.Share, crop.ShareOf(c.Width, c.Height), 6);
            }
        }

        [Fact]
        public void TrimRange_and_Selection_match_contract()
        {
            foreach (var c in Spec.TrimRange)
            {
                var range = new TrimRange(c.Start, c.End);
                Assert.Equal(c.ExpectedStart, range.StartSeconds, 6);
                Assert.Equal(c.ExpectedEnd, range.EndSeconds, 6);
                Assert.Equal(c.ExpectedLength, range.LengthSeconds, 6);
                Assert.Equal(c.FormattedStart, TrimRange.Seconds(range.StartSeconds));

                var clamped = range.ClampTo(c.ClampTo);
                if (c.ClampedEnd.HasValue)
                {
                    Assert.NotNull(clamped);
                    Assert.Equal(c.ClampedEnd.Value, clamped.EndSeconds, 6);
                }
                else
                {
                    Assert.Null(clamped);
                }
            }

            var ts = Spec.TrimSelection;
            var sel = new TrimSelection(ts.Duration, ts.Fps);
            Assert.Equal(ts.InitialMinLength, sel.MinLength, 6);
            Assert.True(sel.IsWholeVideo);
            Assert.Null(sel.ToRange(ts.TailPreservedFileSeconds));

            sel.Nudge(TrimHandle.Start, 1);
            Assert.Equal(ts.NudgeStartPlusOne, sel.Start, 6);
            Assert.Equal(ts.TailPreservedFileSeconds, sel.ToRange(ts.TailPreservedFileSeconds).EndSeconds, 6);

            sel.Move(TrimHandle.End, 5.0);
            Assert.Equal(ts.MoveEndTo5ThenPreview, sel.PreviewTime(TrimHandle.End), 6);

            Assert.Equal(ts.FrameShownAt1s30fps, sel.FrameShown(1.0, 30.0), 6);
            sel.MoveOntoShown(TrimHandle.Start, 1.0, 30.0);
            Assert.Equal(ts.MoveStartOntoShownAt1s, sel.Start, 6);
            sel.MoveOntoShown(TrimHandle.End, 2.0, 30.0);
            Assert.Equal(ts.MoveEndOntoShownAt2s, sel.End, 6);
        }

        [Fact]
        public void Helpers_match_contract()
        {
            foreach (var c in Spec.Seeking)
            {
                var media = new MediaInfo { FormatName = c.FormatName };
                Assert.Equal(c.Expected, Seeking.RunUp(media, c.Seconds), 6);
            }

            foreach (var c in Spec.Format.Size) Assert.Equal(c.Expected, Format.Size(c.Bytes));
            foreach (var c in Spec.Format.Clock) Assert.Equal(c.Expected, Format.Clock(TimeSpan.FromSeconds(c.Seconds)));
            foreach (var c in Spec.Format.Timecode) Assert.Equal(c.Expected, Format.Timecode(c.Seconds, c.Decimals));
            foreach (var c in Spec.Format.ParseTimecode)
            {
                bool ok = Format.TryParseTimecode(c.Text, out double parsed);
                Assert.Equal(c.Ok, ok);
                if (ok) Assert.Equal(c.Seconds, parsed, 6);
            }
            foreach (var c in Spec.Format.Savings) Assert.Equal(c.Expected, Format.Savings(c.Before, c.After));

            var parser = new ProgressParser();
            var snapshots = new List<ProgressSnapshot>();
            foreach (string line in Spec.ProgressParser.Lines)
            {
                var snap = parser.Feed(line);
                if (snap != null) snapshots.Add(snap);
            }
            Assert.Equal(Spec.ProgressParser.Expected.Count, snapshots.Count);
            for (int i = 0; i < snapshots.Count; i++)
            {
                Assert.Equal(Spec.ProgressParser.Expected[i].Seconds, snapshots[i].Seconds, 6);
                Assert.Equal(Spec.ProgressParser.Expected[i].Speed, snapshots[i].Speed, 6);
                Assert.Equal(Spec.ProgressParser.Expected[i].Percent, snapshots[i].Percent(Spec.ProgressParser.DurationSeconds), 6);
                Assert.Equal(Spec.ProgressParser.Expected[i].RemainingSeconds, snapshots[i].Remaining(Spec.ProgressParser.DurationSeconds).Value.TotalSeconds, 6);
            }

            foreach (var c in Spec.CliArgs)
            {
                var parsed = CliArgs.Parse(c.Argv.ToArray());
                Assert.Equal(c.Mode, parsed.Mode.ToString());
                Assert.Equal(c.Quiet, parsed.Quiet);
                Assert.Equal(c.Level, parsed.Level?.ToString());
                Assert.Equal(c.PresetId, parsed.PresetId);
                Assert.Equal(c.Trim, parsed.Trim);
                Assert.Equal(c.Files, parsed.Files);
                Assert.Equal(c.Message, parsed.ToMessage());

                var round = CliArgs.FromMessage(c.Message);
                Assert.Equal(c.Level, round.Level?.ToString());
                Assert.Equal(c.PresetId, round.PresetId);
                Assert.Equal(c.Trim, round.Trim);
                Assert.Equal(c.Files, round.Files);
            }

            foreach (var c in Spec.WindowSizing)
            {
                Assert.Equal(c.Expected, WindowSizing.Width(c.Saved, c.Min, c.Screen));
            }

            foreach (var c in Spec.FrameGrabberArgs)
            {
                var actual = FrameGrabber.BuildArgs(c.Input, c.StreamIndex, c.Seconds, c.Height, c.Exact, c.ToneMap, c.Lean, c.RunUp);
                Assert.Equal(c.ExpectedArgs, actual);
            }

            foreach (var c in Spec.PartPlayer.RateFor)
            {
                Assert.Equal(c.Expected, PartPlayer.RateFor(c.Fps), 6);
            }

            foreach (var c in Spec.ShouldTryHarder)
            {
                var settings = new LevelSettings { Codec = ParseCodec(c.Codec), Quality = c.Quality, TargetSizeMb = c.TargetSizeMb };
                Assert.Equal(c.Expected, Compressor.ShouldTryHarder(settings, c.InputBytes, c.OutputBytes));
            }
        }

        private static void AssertSame(LevelSettings expected, LevelSettings actual) => Assert.True(expected.SameAs(actual));
        private static LevelId ParseLevel(string s) => (LevelId)Enum.Parse(typeof(LevelId), s);
        private static VideoCodec ParseCodec(string s) => (VideoCodec)Enum.Parse(typeof(VideoCodec), s);
        private static EncoderChoice ParseEncoder(string s) => (EncoderChoice)Enum.Parse(typeof(EncoderChoice), s);
        private static EncoderKind ParseEncoderKind(string s) => (EncoderKind)Enum.Parse(typeof(EncoderKind), s);

        [DataContract] private sealed class SpecRoot
        {
            [DataMember(Name = "presets")] public PresetsSpec Presets { get; set; }
            [DataMember(Name = "mediaInfo")] public List<MediaInfoCase> MediaInfo { get; set; }
            [DataMember(Name = "commandBuilder")] public List<CommandBuilderCase> CommandBuilder { get; set; }
            [DataMember(Name = "cropArea")] public List<CropAreaCase> CropArea { get; set; }
            [DataMember(Name = "trimRange")] public List<TrimRangeCase> TrimRange { get; set; }
            [DataMember(Name = "trimSelection")] public TrimSelectionSpec TrimSelection { get; set; }
            [DataMember(Name = "seeking")] public List<SeekingCase> Seeking { get; set; }
            [DataMember(Name = "format")] public FormatSpec Format { get; set; }
            [DataMember(Name = "progressParser")] public ProgressSpec ProgressParser { get; set; }
            [DataMember(Name = "cliArgs")] public List<CliArgsCase> CliArgs { get; set; }
            [DataMember(Name = "windowSizing")] public List<WindowSizingCase> WindowSizing { get; set; }
            [DataMember(Name = "frameGrabberArgs")] public List<FrameGrabberCase> FrameGrabberArgs { get; set; }
            [DataMember(Name = "partPlayer")] public PartPlayerSpec PartPlayer { get; set; }
            [DataMember(Name = "shouldTryHarder")] public List<ShouldTryHarderCase> ShouldTryHarder { get; set; }
        }

        [DataContract] private sealed class PresetsSpec
        {
            [DataMember(Name = "defaults")] public DefaultsSpec Defaults { get; set; }
            [DataMember(Name = "defaultQuality")] public DefaultQualitySpec DefaultQuality { get; set; }
            [DataMember(Name = "cpuCrf")] public List<CpuCrfCase> CpuCrf { get; set; }
            [DataMember(Name = "retiredDefaults")] public List<RetiredDefaultCase> RetiredDefaults { get; set; }
            [DataMember(Name = "levelText")] public List<LevelTextCase> LevelText { get; set; }
        }

        [DataContract] private sealed class DefaultsSpec
        {
            [DataMember(Name = "Light")] public SettingsDto Light { get; set; }
            [DataMember(Name = "Balanced")] public SettingsDto Balanced { get; set; }
            [DataMember(Name = "Maximum")] public SettingsDto Maximum { get; set; }
        }

        [DataContract] private sealed class DefaultQualitySpec
        {
            [DataMember(Name = "H264")] public int H264 { get; set; }
            [DataMember(Name = "Hevc")] public int Hevc { get; set; }
            [DataMember(Name = "Av1")] public int Av1 { get; set; }
        }

        [DataContract] private sealed class SettingsDto
        {
            [DataMember(Name = "codec")] public string Codec { get; set; }
            [DataMember(Name = "encoder")] public string Encoder { get; set; }
            [DataMember(Name = "quality")] public int Quality { get; set; }
            [DataMember(Name = "maxShortSide")] public int MaxShortSide { get; set; }
            [DataMember(Name = "maxFps")] public int MaxFps { get; set; }
            [DataMember(Name = "audioKbps")] public int AudioKbps { get; set; }
            [DataMember(Name = "targetSizeMb")] public int TargetSizeMb { get; set; }
            [DataMember(Name = "extraArgs")] public string ExtraArgs { get; set; }

            public LevelSettings ToSettings() => new LevelSettings
            {
                Codec = ParseCodec(Codec),
                Encoder = ParseEncoder(Encoder),
                Quality = Quality,
                MaxShortSide = MaxShortSide,
                MaxFps = MaxFps,
                AudioKbps = AudioKbps,
                TargetSizeMb = TargetSizeMb,
                ExtraArgs = ExtraArgs ?? "",
            };
        }

        [DataContract] private sealed class CpuCrfCase
        {
            [DataMember(Name = "codec")] public string Codec { get; set; }
            [DataMember(Name = "quality")] public int Quality { get; set; }
            [DataMember(Name = "expected")] public int Expected { get; set; }
        }

        [DataContract] private sealed class RetiredDefaultCase
        {
            [DataMember(Name = "level")] public string Level { get; set; }
            [DataMember(Name = "settings")] public SettingsDto Settings { get; set; }
            [DataMember(Name = "expected")] public bool Expected { get; set; }
        }

        [DataContract] private sealed class LevelTextCase
        {
            [DataMember(Name = "level")] public string Level { get; set; }
            [DataMember(Name = "settings")] public SettingsDto Settings { get; set; }
            [DataMember(Name = "caption")] public string Caption { get; set; }
            [DataMember(Name = "cardTitle")] public string CardTitle { get; set; }
            [DataMember(Name = "cardCaption")] public string CardCaption { get; set; }
            [DataMember(Name = "menuLabel")] public string MenuLabel { get; set; }
            [DataMember(Name = "summary")] public string Summary { get; set; }
            [DataMember(Name = "describe")] public string Describe { get; set; }
        }

        [DataContract] private sealed class MediaInfoCase
        {
            [DataMember(Name = "name")] public string Name { get; set; }
            [DataMember(Name = "ffprobeJson")] public string FFprobeJson { get; set; }
            [DataMember(Name = "expected")] public MediaInfoExpected Expected { get; set; }
        }

        [DataContract] private sealed class MediaInfoExpected
        {
            [DataMember(Name = "hasVideo")] public bool HasVideo { get; set; }
            [DataMember(Name = "videoIndex")] public int VideoIndex { get; set; }
            [DataMember(Name = "displayWidth")] public int DisplayWidth { get; set; }
            [DataMember(Name = "displayHeight")] public int DisplayHeight { get; set; }
            [DataMember(Name = "shownAspect")] public double ShownAspect { get; set; }
            [DataMember(Name = "fps")] public double Fps { get; set; }
            [DataMember(Name = "isHdr")] public bool IsHdr { get; set; }
            [DataMember(Name = "isHighBitDepth")] public bool IsHighBitDepth { get; set; }
            [DataMember(Name = "isFullRange")] public bool IsFullRange { get; set; }
            [DataMember(Name = "isInterlaced")] public bool IsInterlaced { get; set; }
            [DataMember(Name = "hasKeyframeIndex")] public bool HasKeyframeIndex { get; set; }
            [DataMember(Name = "durationSeconds")] public double DurationSeconds { get; set; }
            [DataMember(Name = "startSeconds")] public double StartSeconds { get; set; }
            [DataMember(Name = "pictureSeconds")] public double PictureSeconds { get; set; }
            [DataMember(Name = "audioCount")] public int AudioCount { get; set; }
            [DataMember(Name = "textSubtitleIndexes")] public List<int> TextSubtitleIndexes { get; set; }
        }

        [DataContract] private sealed class CommandBuilderCase
        {
            [DataMember(Name = "name")] public string Name { get; set; }
            [DataMember(Name = "input")] public string Input { get; set; }
            [DataMember(Name = "output")] public string Output { get; set; }
            [DataMember(Name = "encoder")] public string Encoder { get; set; }
            [DataMember(Name = "cpuThreads")] public int CpuThreads { get; set; }
            [DataMember(Name = "targetScale")] public double TargetScale { get; set; }
            [DataMember(Name = "media")] public MediaDto Media { get; set; }
            [DataMember(Name = "settings")] public SettingsDto Settings { get; set; }
            [DataMember(Name = "trim")] public TrimDto Trim { get; set; }
            [DataMember(Name = "crop")] public CropDto Crop { get; set; }
            [DataMember(Name = "expectedArgs")] public List<string> ExpectedArgs { get; set; }
        }

        [DataContract] private sealed class MediaDto
        {
            [DataMember(Name = "durationSeconds")] public double DurationSeconds { get; set; }
            [DataMember(Name = "formatName")] public string FormatName { get; set; }
            [DataMember(Name = "video")] public VideoDto Video { get; set; }
            [DataMember(Name = "audio")] public List<AudioDto> Audio { get; set; }
            [DataMember(Name = "textSubtitleIndexes")] public List<int> TextSubtitleIndexes { get; set; }

            public MediaInfo ToMediaInfo() => new MediaInfo
            {
                DurationSeconds = DurationSeconds,
                FormatName = FormatName,
                Video = new VideoStreamInfo
                {
                    Index = Video.Index,
                    Width = Video.Width,
                    Height = Video.Height,
                    Rotation = Video.Rotation,
                    Fps = Video.Fps,
                    PixFmt = Video.PixFmt,
                    ColorRange = Video.ColorRange,
                    ColorTransfer = Video.ColorTransfer,
                    FieldOrder = Video.FieldOrder,
                },
                Audio = (Audio ?? new List<AudioDto>()).Select(a => new AudioStreamInfo
                {
                    Index = a.Index,
                    Codec = a.Codec,
                    Channels = a.Channels,
                    BitrateBps = a.BitrateBps,
                }).ToList(),
                TextSubtitleIndexes = TextSubtitleIndexes ?? new List<int>(),
            };
        }

        [DataContract] private sealed class VideoDto
        {
            [DataMember(Name = "index")] public int Index { get; set; }
            [DataMember(Name = "width")] public int Width { get; set; }
            [DataMember(Name = "height")] public int Height { get; set; }
            [DataMember(Name = "rotation")] public int Rotation { get; set; }
            [DataMember(Name = "fps")] public double Fps { get; set; }
            [DataMember(Name = "pixFmt")] public string PixFmt { get; set; }
            [DataMember(Name = "colorRange")] public string ColorRange { get; set; }
            [DataMember(Name = "colorTransfer")] public string ColorTransfer { get; set; }
            [DataMember(Name = "fieldOrder")] public string FieldOrder { get; set; }
        }

        [DataContract] private sealed class AudioDto
        {
            [DataMember(Name = "index")] public int Index { get; set; }
            [DataMember(Name = "codec")] public string Codec { get; set; }
            [DataMember(Name = "channels")] public int Channels { get; set; }
            [DataMember(Name = "bitrateBps")] public long BitrateBps { get; set; }
        }

        [DataContract] private sealed class TrimDto
        {
            [DataMember(Name = "start")] public double Start { get; set; }
            [DataMember(Name = "end")] public double End { get; set; }
        }

        [DataContract] private sealed class CropDto
        {
            [DataMember(Name = "left")] public double Left { get; set; }
            [DataMember(Name = "top")] public double Top { get; set; }
            [DataMember(Name = "right")] public double Right { get; set; }
            [DataMember(Name = "bottom")] public double Bottom { get; set; }
        }

        [DataContract] private sealed class CropAreaCase
        {
            [DataMember(Name = "left")] public double Left { get; set; }
            [DataMember(Name = "top")] public double Top { get; set; }
            [DataMember(Name = "right")] public double Right { get; set; }
            [DataMember(Name = "bottom")] public double Bottom { get; set; }
            [DataMember(Name = "width")] public int Width { get; set; }
            [DataMember(Name = "height")] public int Height { get; set; }
            [DataMember(Name = "expected")] public PixelRectDto Expected { get; set; }
            [DataMember(Name = "share")] public double Share { get; set; }
        }

        [DataContract] private sealed class PixelRectDto
        {
            [DataMember(Name = "x")] public int X { get; set; }
            [DataMember(Name = "y")] public int Y { get; set; }
            [DataMember(Name = "width")] public int Width { get; set; }
            [DataMember(Name = "height")] public int Height { get; set; }
        }

        [DataContract] private sealed class TrimRangeCase
        {
            [DataMember(Name = "start")] public double Start { get; set; }
            [DataMember(Name = "end")] public double End { get; set; }
            [DataMember(Name = "clampTo")] public double ClampTo { get; set; }
            [DataMember(Name = "expectedStart")] public double ExpectedStart { get; set; }
            [DataMember(Name = "expectedEnd")] public double ExpectedEnd { get; set; }
            [DataMember(Name = "expectedLength")] public double ExpectedLength { get; set; }
            [DataMember(Name = "clampedEnd")] public double? ClampedEnd { get; set; }
            [DataMember(Name = "formattedStart")] public string FormattedStart { get; set; }
        }

        [DataContract] private sealed class TrimSelectionSpec
        {
            [DataMember(Name = "duration")] public double Duration { get; set; }
            [DataMember(Name = "fps")] public double Fps { get; set; }
            [DataMember(Name = "initialMinLength")] public double InitialMinLength { get; set; }
            [DataMember(Name = "nudgeStartPlusOne")] public double NudgeStartPlusOne { get; set; }
            [DataMember(Name = "moveEndTo5ThenPreview")] public double MoveEndTo5ThenPreview { get; set; }
            [DataMember(Name = "frameShownAt1s30fps")] public double FrameShownAt1s30fps { get; set; }
            [DataMember(Name = "moveStartOntoShownAt1s")] public double MoveStartOntoShownAt1s { get; set; }
            [DataMember(Name = "moveEndOntoShownAt2s")] public double MoveEndOntoShownAt2s { get; set; }
            [DataMember(Name = "tailPreservedFileSeconds")] public double TailPreservedFileSeconds { get; set; }
        }

        [DataContract] private sealed class SeekingCase
        {
            [DataMember(Name = "formatName")] public string FormatName { get; set; }
            [DataMember(Name = "seconds")] public double Seconds { get; set; }
            [DataMember(Name = "expected")] public double Expected { get; set; }
        }

        [DataContract] private sealed class FormatSpec
        {
            [DataMember(Name = "size")] public List<SizeCase> Size { get; set; }
            [DataMember(Name = "clock")] public List<ClockCase> Clock { get; set; }
            [DataMember(Name = "timecode")] public List<TimecodeCase> Timecode { get; set; }
            [DataMember(Name = "parseTimecode")] public List<ParseTimecodeCase> ParseTimecode { get; set; }
            [DataMember(Name = "savings")] public List<SavingsCase> Savings { get; set; }
        }

        [DataContract] private sealed class SizeCase
        {
            [DataMember(Name = "bytes")] public long Bytes { get; set; }
            [DataMember(Name = "expected")] public string Expected { get; set; }
        }

        [DataContract] private sealed class ClockCase
        {
            [DataMember(Name = "seconds")] public double Seconds { get; set; }
            [DataMember(Name = "expected")] public string Expected { get; set; }
        }

        [DataContract] private sealed class TimecodeCase
        {
            [DataMember(Name = "seconds")] public double Seconds { get; set; }
            [DataMember(Name = "decimals")] public int Decimals { get; set; }
            [DataMember(Name = "expected")] public string Expected { get; set; }
        }

        [DataContract] private sealed class ParseTimecodeCase
        {
            [DataMember(Name = "text")] public string Text { get; set; }
            [DataMember(Name = "ok")] public bool Ok { get; set; }
            [DataMember(Name = "seconds")] public double Seconds { get; set; }
        }

        [DataContract] private sealed class SavingsCase
        {
            [DataMember(Name = "before")] public long Before { get; set; }
            [DataMember(Name = "after")] public long After { get; set; }
            [DataMember(Name = "expected")] public string Expected { get; set; }
        }

        [DataContract] private sealed class ProgressSpec
        {
            [DataMember(Name = "lines")] public List<string> Lines { get; set; }
            [DataMember(Name = "durationSeconds")] public double DurationSeconds { get; set; }
            [DataMember(Name = "expected")] public List<ProgressExpected> Expected { get; set; }
        }

        [DataContract] private sealed class ProgressExpected
        {
            [DataMember(Name = "seconds")] public double Seconds { get; set; }
            [DataMember(Name = "speed")] public double Speed { get; set; }
            [DataMember(Name = "percent")] public double Percent { get; set; }
            [DataMember(Name = "remainingSeconds")] public double RemainingSeconds { get; set; }
        }

        [DataContract] private sealed class CliArgsCase
        {
            [DataMember(Name = "argv")] public List<string> Argv { get; set; }
            [DataMember(Name = "mode")] public string Mode { get; set; }
            [DataMember(Name = "quiet")] public bool Quiet { get; set; }
            [DataMember(Name = "level")] public string Level { get; set; }
            [DataMember(Name = "presetId")] public string PresetId { get; set; }
            [DataMember(Name = "trim")] public bool Trim { get; set; }
            [DataMember(Name = "files")] public List<string> Files { get; set; }
            [DataMember(Name = "message")] public string Message { get; set; }
        }

        [DataContract] private sealed class WindowSizingCase
        {
            [DataMember(Name = "saved")] public double Saved { get; set; }
            [DataMember(Name = "min")] public double Min { get; set; }
            [DataMember(Name = "screen")] public double Screen { get; set; }
            [DataMember(Name = "expected")] public double? Expected { get; set; }
        }

        [DataContract] private sealed class FrameGrabberCase
        {
            [DataMember(Name = "name")] public string Name { get; set; }
            [DataMember(Name = "input")] public string Input { get; set; }
            [DataMember(Name = "streamIndex")] public int StreamIndex { get; set; }
            [DataMember(Name = "seconds")] public double Seconds { get; set; }
            [DataMember(Name = "height")] public int Height { get; set; }
            [DataMember(Name = "exact")] public bool Exact { get; set; }
            [DataMember(Name = "toneMap")] public bool ToneMap { get; set; }
            [DataMember(Name = "lean")] public bool Lean { get; set; }
            [DataMember(Name = "runUp")] public double RunUp { get; set; }
            [DataMember(Name = "expectedArgs")] public List<string> ExpectedArgs { get; set; }
        }

        [DataContract] private sealed class PartPlayerSpec
        {
            [DataMember(Name = "rateFor")] public List<RateForCase> RateFor { get; set; }
        }

        [DataContract] private sealed class RateForCase
        {
            [DataMember(Name = "fps")] public double Fps { get; set; }
            [DataMember(Name = "expected")] public double Expected { get; set; }
        }

        [DataContract] private sealed class ShouldTryHarderCase
        {
            [DataMember(Name = "codec")] public string Codec { get; set; }
            [DataMember(Name = "quality")] public int Quality { get; set; }
            [DataMember(Name = "targetSizeMb")] public int TargetSizeMb { get; set; }
            [DataMember(Name = "inputBytes")] public long InputBytes { get; set; }
            [DataMember(Name = "outputBytes")] public long OutputBytes { get; set; }
            [DataMember(Name = "expected")] public bool Expected { get; set; }
        }
    }
}
