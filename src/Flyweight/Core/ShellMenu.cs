using System;
using System.Collections.Generic;
using System.Linq;
using Microsoft.Win32;

namespace Flyweight.Core
{
    /// <summary>
    /// The right-click "Compress video" menu. It's plain registry entries rather than a shell
    /// extension DLL, so nothing loads into Explorer and it costs nothing until it's clicked.
    /// </summary>
    public static class ShellMenu
    {
        private const string VerbName = "Flyweight";
        private const string MenuKey = "Flyweight.Menu";
        private const string CustomKeyPrefix = "4_";
        private const string TrimKey = "9_trim";
        private const int SeparatorBefore = 0x20;

        private static readonly (string Key, string Cli, LevelId Level)[] Items =
        {
            ("1_light", "light", LevelId.Light),
            ("2_balanced", "balanced", LevelId.Balanced),
            ("3_maximum", "maximum", LevelId.Maximum),
        };

        /// <param name="classes">Normally HKCU\Software\Classes, which needs no admin rights.</param>
        public static void Register(RegistryKey classes, string exePath, IEnumerable<CustomPreset> customPresets = null, AppSettings settings = null)
        {
            // Start clean, so an update also removes anything an older version added that's gone now.
            Unregister(classes);
            WriteLevels(classes, exePath, settings);

            // Last in the list, after the custom presets, because it does something different from them.
            using (var key = classes.CreateSubKey($@"{MenuKey}\shell\{TrimKey}"))
            {
                key.SetValue("MUIVerb", "Trim or crop first…");
                key.SetValue("MultiSelectModel", "Player");
                key.SetValue("CommandFlags", SeparatorBefore, RegistryValueKind.DWord);
            }
            using (var command = classes.CreateSubKey($@"{MenuKey}\shell\{TrimKey}\command"))
            {
                command.SetValue(null, $"\"{exePath}\" --trim \"%1\"");
            }

            foreach (string extension in VideoFiles.MenuExtensions)
            {
                // SystemFileAssociations applies whichever player is the default for the file type.
                using (var verb = classes.CreateSubKey($@"SystemFileAssociations\{extension}\shell\{VerbName}"))
                {
                    verb.SetValue("MUIVerb", "Compress video");
                    verb.SetValue("Icon", $"\"{exePath}\",0");
                    verb.SetValue("ExtendedSubCommandsKey", MenuKey);
                    verb.SetValue("MultiSelectModel", "Player");
                }
            }

            UpdateCustomPresets(classes, exePath, customPresets);
        }

        /// <summary>Updates the three built-in level labels and all custom presets in the right-click menu.</summary>
        public static void UpdateMenu(RegistryKey classes, string exePath, AppSettings settings)
        {
            WriteLevels(classes, exePath, settings);
            UpdateCustomPresets(classes, exePath, settings?.CustomPresets);
        }

        private static void WriteLevels(RegistryKey classes, string exePath, AppSettings settings)
        {
            foreach (var item in Items)
            {
                var levelSettings = settings == null ? Presets.Default(item.Level) : settings.Get(item.Level);
                string label = LevelText.MenuLabel(item.Level, levelSettings).Replace("&", "&&");
                using (var key = classes.CreateSubKey($@"{MenuKey}\shell\{item.Key}"))
                {
                    key.SetValue("MUIVerb", label);
                    key.SetValue("MultiSelectModel", "Player");
                }
                using (var command = classes.CreateSubKey($@"{MenuKey}\shell\{item.Key}\command"))
                {
                    command.SetValue(null, $"\"{exePath}\" --level {item.Cli} \"%1\"");
                }
            }
        }

        /// <summary>Rewrites just the custom preset entries, which is quick enough to do as a name is typed.</summary>
        public static void UpdateCustomPresets(RegistryKey classes, string exePath, IEnumerable<CustomPreset> presets)
        {
            using (var shell = classes.CreateSubKey($@"{MenuKey}\shell"))
            {
                foreach (string name in shell.GetSubKeyNames().Where(n => n.StartsWith(CustomKeyPrefix, StringComparison.Ordinal)))
                {
                    shell.DeleteSubKeyTree(name);
                }
            }

            int index = 0;
            foreach (var preset in presets ?? Enumerable.Empty<CustomPreset>())
            {
                // Explorer sorts these by key name, so the number keeps them in the order given.
                string key = $@"{MenuKey}\shell\{CustomKeyPrefix}{index:000}";
                using (var item = classes.CreateSubKey(key))
                {
                    // A lone & would underline the next letter instead of showing up.
                    item.SetValue("MUIVerb", preset.Name.Replace("&", "&&"));
                    item.SetValue("MultiSelectModel", "Player");
                    if (index == 0) item.SetValue("CommandFlags", SeparatorBefore, RegistryValueKind.DWord);
                }
                using (var command = classes.CreateSubKey(key + @"\command"))
                {
                    command.SetValue(null, $"\"{exePath}\" --preset {preset.Id} \"%1\"");
                }
                index++;
            }
        }

        public static void Unregister(RegistryKey classes)
        {
            classes.DeleteSubKeyTree(MenuKey, throwOnMissingSubKey: false);

            foreach (string extension in VideoFiles.Extensions)
            {
                string association = $@"SystemFileAssociations\{extension}";
                classes.DeleteSubKeyTree($@"{association}\shell\{VerbName}", throwOnMissingSubKey: false);
                DeleteIfEmpty(classes, $@"{association}\shell");
                DeleteIfEmpty(classes, association);
            }
        }

        private static void DeleteIfEmpty(RegistryKey classes, string path)
        {
            using (var key = classes.OpenSubKey(path))
            {
                if (key == null || key.SubKeyCount > 0 || key.ValueCount > 0) return;
            }
            classes.DeleteSubKey(path, throwOnMissingSubKey: false);
        }
    }
}
