using System.Diagnostics;
using System.Text.Json;
using Marketplace.Api.Configuration;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Packages;

public sealed record ValidationError(string Path, string Message);

/// <summary>
/// What <c>validate-source inspect --json</c> reports for a source tree: the verdict (<see cref="Fatal"/>,
/// <see cref="Errors"/>, credential findings included) and the facts the server stores.
/// </summary>
public sealed record InspectReport(
    string? Fatal,
    ValidationError[] Errors,
    int ValidInstalls,
    int FileCount,
    long TotalBytes,
    string? SourceId,
    InspectedPackage[] Packages)
{
    public bool Accepted => Fatal is null && Errors.Length == 0 && ValidInstalls > 0;

    /// <summary>The verdict as a list: the fatal problem alone, or every error.</summary>
    public ValidationError[] Problems => Fatal is { } fatal ? [new ValidationError("", fatal)] : Errors.Length > 0 ? Errors : [new ValidationError("", "The package failed validation.")];
}

/// <summary>What <c>validate-source stage</c> wraps into a one-package source zip at <see cref="OutputZip"/>.</summary>
public sealed record StagingRequest(string InputDirectory, string OutputZip, string Namespace, string PackageId, string? Name, string? Description);

/// <summary>A package <c>validate-source discover</c> found: <see cref="Path"/> is relative to the repository, empty for its root.</summary>
public sealed record DiscoveredPackage(string Path, string PackageId);

/// <summary>
/// What a repository publishes, and the skill folders that are not packages (<see cref="ValidationError.Path"/> is the
/// folder). <see cref="Fatal"/> says why nothing could be discovered, such as a repository without any SKILL.md.
/// </summary>
public sealed record Discovery(IReadOnlyList<DiscoveredPackage> Packages, IReadOnlyList<ValidationError> Errors, string? Fatal = null);

public interface IPackageValidator
{
    /// <summary>Validates a source tree, scans it for credentials, and describes its packages, in one process call.</summary>
    Task<InspectReport> InspectAsync(string sourceDirectory, CancellationToken cancellationToken);

    /// <summary>Wraps a skill, a folder of skills, an MCP document, or a source tree; throws a 422 <see cref="ProblemException"/> when it cannot.</summary>
    Task StageAsync(StagingRequest request, CancellationToken cancellationToken);

    /// <summary>Finds the skill packages in a repository, or says why it found none.</summary>
    Task<Discovery> DiscoverAsync(string repositoryDirectory, string ns, CancellationToken cancellationToken);
}

/// <summary>
/// Runs the Rust <c>validate-source</c> binary so the server and the clients agree on every manifest rule.
/// There is one validator.
/// </summary>
public sealed class ProcessPackageValidator(IOptions<ValidatorOptions> options, ILogger<ProcessPackageValidator> logger) : IPackageValidator
{
    private static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web);

    public async Task<InspectReport> InspectAsync(string sourceDirectory, CancellationToken cancellationToken)
    {
        var (stdout, stderr) = await RunAsync(["inspect", "--json", sourceDirectory], cancellationToken);
        var report = Parse<InspectReport>(stdout, stderr)
            ?? new InspectReport(stderr.Length > 0 ? stderr : "The validator produced no output.", [], 0, 0, 0, null, []);
        return report with
        {
            Fatal = report.Fatal is { } fatal ? Relative(fatal, sourceDirectory) : null,
            Errors = (report.Errors ?? []).Select(error => new ValidationError(Relative(error.Path, sourceDirectory), Relative(error.Message, sourceDirectory))).ToArray(),
            Packages = report.Packages ?? [],
        };
    }

    public async Task StageAsync(StagingRequest request, CancellationToken cancellationToken)
    {
        List<string> arguments = ["stage", "--namespace", request.Namespace, "--package-id", request.PackageId];
        if (request.Name is { Length: > 0 } name)
        {
            arguments.AddRange(["--name", name]);
        }

        if (request.Description is { Length: > 0 } description)
        {
            arguments.AddRange(["--description", description]);
        }

        arguments.AddRange([request.InputDirectory, request.OutputZip]);
        var (stdout, stderr) = await RunAsync(arguments, cancellationToken);
        if (Parse<FatalReport>(stdout, stderr)?.Fatal is { } fatal)
        {
            throw new ProblemException(422, Relative(fatal, request.InputDirectory));
        }

        if (!File.Exists(request.OutputZip))
        {
            throw new InvalidOperationException($"The validator did not stage the upload: {stderr}");
        }
    }

    public async Task<Discovery> DiscoverAsync(string repositoryDirectory, string ns, CancellationToken cancellationToken)
    {
        var (stdout, stderr) = await RunAsync(["discover", "--namespace", ns, repositoryDirectory], cancellationToken);
        var report = Parse<DiscoveryReport>(stdout, stderr) ?? throw new InvalidOperationException($"The validator found nothing to report: {stderr}");
        if (report.Fatal is { } fatal)
        {
            // A repository with no SKILL.md may still hold MCP documents; the caller decides whether that is an error.
            return new Discovery([], [], Relative(fatal, repositoryDirectory));
        }

        return new Discovery(report.Packages ?? [], report.Errors ?? []);
    }

    /// <summary>The server's scratch folder means nothing to the person uploading, so paths are shown relative to their upload.</summary>
    private static string Relative(string text, string directory) =>
        text.Replace(directory + Path.DirectorySeparatorChar, string.Empty, StringComparison.Ordinal).Replace(directory, "the upload", StringComparison.Ordinal);

    private async Task<(string Stdout, string Stderr)> RunAsync(IEnumerable<string> arguments, CancellationToken cancellationToken)
    {
        var start = new ProcessStartInfo(options.Value.Path)
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
        };
        foreach (var argument in arguments)
        {
            start.ArgumentList.Add(argument);
        }

        using var process = new Process { StartInfo = start };
        try
        {
            process.Start();
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            logger.LogError(error, "Could not start the validator at {Path}.", options.Value.Path);
            throw new ProblemException(503, "The package validator is unavailable, so nothing can be published right now. Tell the marketplace admins.");
        }

        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(options.Value.TimeoutSeconds));
        var stdoutTask = process.StandardOutput.ReadToEndAsync(timeout.Token);
        var stderrTask = process.StandardError.ReadToEndAsync(timeout.Token);
        try
        {
            await process.WaitForExitAsync(timeout.Token);
        }
        catch (OperationCanceledException)
        {
            try
            {
                process.Kill(entireProcessTree: true);
            }
            catch (InvalidOperationException)
            {
            }

            cancellationToken.ThrowIfCancellationRequested();
            logger.LogWarning("The validator did not finish within {Seconds} seconds.", options.Value.TimeoutSeconds);
            throw new ProblemException(503, $"Checking the package took longer than {options.Value.TimeoutSeconds} seconds. Try again; a very large package may need to be split.");
        }

        var stdout = await stdoutTask;
        var stderr = await stderrTask;
        if (process.ExitCode == 2)
        {
            throw new InvalidOperationException($"The validator rejected its arguments: {stderr.Trim()}");
        }

        return (stdout.Trim(), stderr.Trim());
    }

    /// <summary>The single JSON document the validator prints, or null when it printed nothing.</summary>
    private T? Parse<T>(string stdout, string stderr)
        where T : class
    {
        if (stdout.Length == 0)
        {
            return null;
        }

        try
        {
            return JsonSerializer.Deserialize<T>(stdout, JsonOptions) ?? throw new JsonException("empty document");
        }
        catch (JsonException error)
        {
            logger.LogError(error, "Validator output was not JSON: {Output} {Error}", stdout, stderr);
            throw new InvalidOperationException("The validator produced malformed output.", error);
        }
    }

    private sealed record FatalReport(string? Fatal);

    private sealed record DiscoveryReport(DiscoveredPackage[]? Packages, ValidationError[]? Errors, string? Fatal);
}
