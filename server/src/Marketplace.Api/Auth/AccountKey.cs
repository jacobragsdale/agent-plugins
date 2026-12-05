namespace Marketplace.Api.Auth;

/// <summary>
/// The one place accounts are compared. Kerberos names a caller <c>jane@CORP.EXAMPLE.COM</c>, Windows writes
/// <c>CORP\jane</c>, and an OIDC token may carry <c>jane@corp.contoso.com</c>: all three are the key
/// <c>corp\jane</c> (the realm's first label is the NetBIOS domain). A bare <c>jane</c> stays <c>jane</c>.
/// The V2 migration computes the same key in SQL (<c>marketplace_account_key</c>).
/// </summary>
public static class AccountKey
{
    public static string Canonical(string account)
    {
        account = account.Trim();
        var (domain, username) = Split(account);
        return domain is null ? username.ToLowerInvariant() : $"{domain.Split('.')[0].ToLowerInvariant()}\\{username.ToLowerInvariant()}";
    }

    /// <summary><c>CORP\jacob</c> and <c>jacob@corp.example</c> both yield <c>jacob</c>.</summary>
    public static string Username(string account) => Split(account.Trim()).Username;

    public static bool HasDomain(string key) => key.Contains('\\');

    /// <summary>
    /// Whether a configured entry (<c>Auth:AdminAccounts</c>, <c>Auth:OfficialPublishers</c>) names the account:
    /// the same key, or a bare username that matches the account's username in any domain.
    /// </summary>
    public static bool Matches(string entry, string account)
    {
        var entryKey = Canonical(entry);
        var accountKey = Canonical(account);
        return entryKey == accountKey || (!HasDomain(entryKey) && entryKey == Username(accountKey));
    }

    private static (string? Domain, string Username) Split(string account)
    {
        var backslash = account.LastIndexOf('\\');
        if (backslash >= 0)
        {
            return (backslash > 0 ? account[..backslash] : null, account[(backslash + 1)..]);
        }

        var at = account.IndexOf('@');
        return at > 0 ? (account[(at + 1)..], account[..at]) : (null, account);
    }
}
