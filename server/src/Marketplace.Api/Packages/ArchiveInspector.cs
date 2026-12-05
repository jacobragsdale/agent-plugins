using System.IO.Compression;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Marketplace.Api.Packages;

/// <summary>
/// Reads a zip upload safely: no absolute paths, no <c>..</c>, no symlinks, bounded file count and
/// uncompressed size. What the package holds is the validator's to say (<c>validate-source inspect</c>).
/// </summary>
public static class ArchiveInspector
{
    public const string ManifestFile = "agent-plugins.json";

    /// <summary>The clients' limits for one package archive.</summary>
    public const long MaxArchiveBytes = 50L * 1024 * 1024;
    public const long MaxUncompressedBytes = 50L * 1024 * 1024;
    public const int MaxFiles = 2000;

    /// <summary>Files and folders together, as the desktop app counts entries.</summary>
    public const int MaxEntries = 2 * MaxFiles;
    private const int SymlinkMode = 0xA000;

    /// <summary>The package entry of the archive's <c>agent-plugins.json</c>, stored with the version; the validator has accepted it.</summary>
    public static JsonObject PackageManifest(ReadOnlyMemory<byte> bytes)
    {
        var text = ReadEntry(bytes.ToArray(), ManifestFile) ?? throw new ProblemException(422, $"The archive has no {ManifestFile} at its root.");
        try
        {
            return (JsonNode.Parse(text) as JsonObject)?["packages"] is JsonArray { Count: 1 } packages && packages[0] is JsonObject package
                ? (JsonObject)package.DeepClone()
                : throw new ProblemException(422, "A marketplace upload must contain exactly one package.");
        }
        catch (JsonException error)
        {
            throw new ProblemException(422, $"{ManifestFile} is not valid JSON: {error.Message}");
        }
    }

    /// <summary>One UTF-8 file under the archive's root, by its path relative to the root, or null when it is not there.</summary>
    public static string? ReadEntry(byte[] archive, string path)
    {
        using var zip = OpenZip(new MemoryStream(archive, writable: false));
        var prefix = RootPrefix(zip.Entries.Select(entry => entry.FullName).ToArray());
        var entry = zip.GetEntry(prefix + path.TrimStart('/'));
        if (entry is null || entry.FullName.EndsWith('/'))
        {
            return null;
        }

        using var reader = new StreamReader(entry.Open());
        return reader.ReadToEnd();
    }

    /// <summary>Every file under the archive's root, by its path relative to the root.</summary>
    public static Dictionary<string, byte[]> ReadFiles(byte[] archive)
    {
        using var zip = OpenZip(new MemoryStream(archive, writable: false));
        var prefix = RootPrefix(zip.Entries.Select(entry => entry.FullName).ToArray());
        var files = new Dictionary<string, byte[]>(StringComparer.Ordinal);
        foreach (var entry in zip.Entries.Where(entry => entry.FullName.StartsWith(prefix, StringComparison.Ordinal) && !entry.FullName.EndsWith('/')))
        {
            using var stream = entry.Open();
            using var buffer = new MemoryStream();
            stream.CopyTo(buffer);
            files[entry.FullName[prefix.Length..]] = buffer.ToArray();
        }

        return files;
    }

    /// <summary>
    /// Applies the size, entry-count, and path checks without requiring a manifest. An archive
    /// without <c>agent-plugins.json</c> at its root holds a bare skill or skills to wrap.
    /// </summary>
    public static (string Prefix, bool HasManifest) Survey(ReadOnlyMemory<byte> bytes)
    {
        using var stream = new MemoryStream(bytes.ToArray(), writable: false);
        using var zip = OpenZip(stream);
        var (names, prefix) = Scan(zip, bytes.Length);
        return (prefix, names.Contains(prefix + ManifestFile));
    }

    /// <summary>Extracts the source root into <paramref name="destination"/> for validation.</summary>
    public static void ExtractTo(ReadOnlyMemory<byte> bytes, string rootPrefix, string destination)
    {
        using var stream = new MemoryStream(bytes.ToArray(), writable: false);
        using var zip = OpenZip(stream);
        var root = Path.GetFullPath(destination);
        Directory.CreateDirectory(root);
        foreach (var entry in zip.Entries)
        {
            var name = SafeName(entry);
            if (name is null || !name.StartsWith(rootPrefix, StringComparison.Ordinal))
            {
                continue;
            }

            var relative = name[rootPrefix.Length..];
            if (relative.Length == 0)
            {
                continue;
            }

            var target = Path.GetFullPath(Path.Combine(root, relative));
            if (!target.StartsWith(root + Path.DirectorySeparatorChar, StringComparison.Ordinal))
            {
                throw new ProblemException(422, $"Entry escapes the archive root: {entry.FullName}");
            }

            if (relative.EndsWith('/'))
            {
                Directory.CreateDirectory(target);
                continue;
            }

            Directory.CreateDirectory(Path.GetDirectoryName(target)!);
            try
            {
                entry.ExtractToFile(target, overwrite: false);
            }
            catch (InvalidDataException error)
            {
                throw new ProblemException(422, $"{entry.FullName} is corrupt in the archive: {error.Message}");
            }

            if (!OperatingSystem.IsWindows() && ((entry.ExternalAttributes >> 16) & 0x49) != 0)
            {
                File.SetUnixFileMode(target, File.GetUnixFileMode(target) | UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute);
            }
        }
    }

    public static ZipArchive OpenZip(Stream stream)
    {
        try
        {
            return new ZipArchive(stream, ZipArchiveMode.Read, leaveOpen: true);
        }
        catch (InvalidDataException error)
        {
            throw new ProblemException(422, $"The upload is not a zip archive: {error.Message}");
        }
    }

    /// <summary>Returns the normalized entry name, or null for a directory placeholder without content.</summary>
    public static string? SafeName(ZipArchiveEntry entry)
    {
        var name = entry.FullName;
        if (name.Length == 0)
        {
            return null;
        }

        SafePath(name);
        if (((entry.ExternalAttributes >> 16) & 0xF000) == SymlinkMode)
        {
            throw new ProblemException(422, $"Symbolic links are not accepted: {name}");
        }

        return name;
    }

    /// <summary>Rejects backslashes, absolute paths, and <c>.</c> or <c>..</c> segments in a relative path.</summary>
    public static void SafePath(string name)
    {
        if (name.Contains('\\'))
        {
            throw new ProblemException(422, $"Entry uses backslashes: {name}");
        }

        if (name.StartsWith('/') || name.Length > 1 && name[1] == ':')
        {
            throw new ProblemException(422, $"Entry has an absolute path: {name}");
        }

        if (name.Split('/').Any(segment => segment is ".." or "."))
        {
            throw new ProblemException(422, $"Entry contains a relative path segment: {name}");
        }
    }

    private static (List<string> Names, string Prefix) Scan(ZipArchive zip, long archiveBytes)
    {
        if (archiveBytes > MaxArchiveBytes)
        {
            throw new ProblemException(422, "The archive is larger than the 50 MB limit.");
        }

        var files = zip.Entries.Count(entry => !entry.FullName.EndsWith('/'));
        if (files > MaxFiles || zip.Entries.Count > MaxEntries)
        {
            throw new ProblemException(422, $"The archive has more than {MaxFiles:N0} files, the most a client installs from one package.");
        }

        var names = zip.Entries.Select(SafeName).OfType<string>().ToList();
        CheckUnique(names);
        if (zip.Entries.Sum(entry => entry.Length) > MaxUncompressedBytes)
        {
            throw new ProblemException(422, $"The archive expands to more than {MaxUncompressedBytes / 1024 / 1024} MB, the most a client installs from one package.");
        }

        return (names, RootPrefix(names));
    }

    /// <summary>
    /// Rejects two entries with one name, ignoring case because installs land on Windows, and a file
    /// that another entry uses as a directory. Either would fail or overwrite on extraction.
    /// </summary>
    private static void CheckUnique(List<string> names)
    {
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var files = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var name in names)
        {
            if (!seen.Add(name))
            {
                throw new ProblemException(422, $"The archive holds {name} more than once (names are compared ignoring case).");
            }

            if (!name.EndsWith('/'))
            {
                files.Add(name);
            }
        }

        foreach (var name in names)
        {
            for (var slash = name.IndexOf('/'); slash > 0; slash = name.IndexOf('/', slash + 1))
            {
                if (files.Contains(name[..slash]))
                {
                    throw new ProblemException(422, $"The archive holds {name[..slash]} as both a file and a folder.");
                }
            }
        }
    }

    /// <summary>When every entry lives under one top-level directory, that directory is the root.</summary>
    public static string RootPrefix(IReadOnlyList<string> names)
    {
        if (names.Any(name => name == ManifestFile))
        {
            return string.Empty;
        }

        string? top = null;
        foreach (var name in names)
        {
            var slash = name.IndexOf('/');
            if (slash <= 0)
            {
                return string.Empty;
            }

            var candidate = name[..slash];
            if (top is null)
            {
                top = candidate;
            }
            else if (top != candidate)
            {
                return string.Empty;
            }
        }

        return top is null ? string.Empty : top + "/";
    }
}
