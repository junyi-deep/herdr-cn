# Windows PowerShell 5.1 or PowerShell 7. Only the public manifest's initial
# HTTPS request or, with -AssetHost, a TLS-only check of the release CDN.
# No redirect, retry, credentials, PAC execution or route fallback.
[CmdletBinding()]
param([string]$ProfileDir, [switch]$AssetHost)

$ErrorActionPreference = 'Stop'
try {
    if ($env:OS -ne 'Windows_NT') { throw 'Windows required' }
    if (-not $PSBoundParameters.ContainsKey('ProfileDir')) {
        $ProfileDir = $env:HERDR_CN_HOME
        if (-not $ProfileDir) {
            $config = $env:XDG_CONFIG_HOME
            if (-not $config) { $config = Join-Path $HOME '.config' }
            $ProfileDir = Join-Path $config 'herdr-cn'
        }
    }
    if ([string]::IsNullOrWhiteSpace($ProfileDir)) { throw 'Missing profile' }
    $ProfileDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ProfileDir)
    if (-not ('HerdrUpdateProbeV3' -as [type])) {
        $options = @{}
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            $options.ReferencedAssemblies = @('System.Runtime.Serialization.dll', 'System.Xml.dll')
        }
        # Keep the callback in managed code. TLS callbacks can run on threads
        # without a PowerShell runspace. Unmapped profile fields are skipped.
        Add-Type @options -TypeDefinition @'
using System;
using System.IO;
using System.Net.Security;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using System.Security.Authentication;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Text.RegularExpressions;

public static class HerdrUpdateProbeV3 {
    const string Manifest = "/junyi-deep/herdr-cn/releases/latest/download/latest.json";

    [DataContract] class Profile {
        [DataMember(Name="mode", IsRequired=true)] public string Mode { get; set; }
        [DataMember(Name="address")] public string Address { get; set; }
    }

    [StructLayout(LayoutKind.Sequential)] struct UserConfig {
        public int AutoDetect;
        public IntPtr Pac, Server, Exceptions;
    }
    [StructLayout(LayoutKind.Sequential)] struct WinConfig {
        public int Access;
        public IntPtr Server, Exceptions;
    }
    [DllImport("winhttp.dll", SetLastError=true)] static extern bool WinHttpGetIEProxyConfigForCurrentUser(out UserConfig cfg);
    [DllImport("winhttp.dll")] static extern bool WinHttpGetDefaultProxyConfiguration(out WinConfig cfg);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalFree(IntPtr p);

    static Uri Proxy(string value, bool system) {
        if (system && value == null) return null;
        if (system && !value.Contains("://")) value = "http://" + value;
        Uri uri;
        if (String.IsNullOrEmpty(value) || !Regex.IsMatch(value, @"\Ahttp://(?:[a-zA-Z0-9._-]+|\[[a-fA-F0-9:]+\])(?::[0-9]+)?/?\z", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant)
            || !Uri.TryCreate(value, UriKind.Absolute, out uri) || uri.Port < 1)
            throw new InvalidDataException();
        // libcurl's HTTP proxy default differs from System.Uri's HTTP port.
        if (!Regex.IsMatch(value, @":[0-9]+/?\z")) return new UriBuilder(uri) { Port = 1080 }.Uri;
        return uri;
    }

    // Mirror the current-user static policy in network/system.rs for this host.
    // An unreadable or unsupported selected proxy is never treated as direct.
    static Uri SystemRoute(StringBuilder log, string host) {
        UserConfig cfg;
        if (!WinHttpGetIEProxyConfigForCurrentUser(out cfg)) {
            if (Marshal.GetLastWin32Error() != 2) throw new IOException();
            log.AppendLine("Windows user: no static settings");
            return null;
        }
        try {
            string servers = Marshal.PtrToStringUni(cfg.Server) ?? "";
            string rules = Marshal.PtrToStringUni(cfg.Exceptions) ?? "";
            string common = null, http = null, https = null;
            foreach (string part in servers.Split(';', ' ', '\t')) {
                if (part.Length == 0) continue;
                if (part.StartsWith("https=", StringComparison.OrdinalIgnoreCase)) https = part.Substring(6);
                else if (part.StartsWith("http=", StringComparison.OrdinalIgnoreCase)) http = part.Substring(5);
                else if (!part.Contains("=")) common = part;
            }
            Proxy(http ?? common, true);
            Uri proxy = Proxy(https ?? common, true);
            bool bypass = false;
            foreach (string rule in rules.Split(';', ',', ' ', '\t')) {
                string name = rule.TrimEnd('.');
                if (rule == "*" || name.Equals(host, StringComparison.OrdinalIgnoreCase)
                    || (name.StartsWith("*.") && host.EndsWith(name.Substring(1), StringComparison.OrdinalIgnoreCase))) bypass = true;
            }
            log.AppendLine("Windows user: HTTPS proxy=" + (proxy != null) + " bypass=" + bypass
                + " PAC=" + (cfg.Pac != IntPtr.Zero) + " autodetect=" + (cfg.AutoDetect != 0));
            return bypass ? null : proxy;
        } finally { GlobalFree(cfg.Server); GlobalFree(cfg.Exceptions); GlobalFree(cfg.Pac); }
    }

    static Uri Route(string folder, StringBuilder log, string host) {
        Profile app;
        try {
            using (var file = File.OpenRead(Path.Combine(folder, "update-network.json"))) {
                app = (Profile)new DataContractJsonSerializer(typeof(Profile)).ReadObject(file);
            }
        } catch (FileNotFoundException) { app = new Profile { Mode = "direct" }; }
        if (app.Mode != "direct" && app.Mode != "system" && app.Mode != "http") throw new InvalidDataException();
        Uri system = null;
        bool known = true;
        try { system = SystemRoute(log, host); }
        catch {
            log.AppendLine("Windows user: unavailable or unsupported");
            if (app.Mode == "system") throw;
            known = false;
        }
        WinConfig cfg;
        if (WinHttpGetDefaultProxyConfiguration(out cfg)) {
            try {
                string access = cfg.Access == 1 ? "direct" : cfg.Access == 3 ? "named proxy" : "other";
                log.AppendLine("WinHTTP default: " + access + " (actual revocation route unknown)");
            }
            finally { GlobalFree(cfg.Server); GlobalFree(cfg.Exceptions); }
        }
        Uri selected = app.Mode == "system" ? system : app.Mode == "http" ? Proxy(app.Address, false) : null;
        log.AppendLine("Herdr mode=" + app.Mode + " initial route=" + (selected == null ? "direct" : "HTTP proxy")
            + " matches Windows user route=" + (known ? (selected == system).ToString() : "unknown"));
        return selected;
    }

    // Match only id-ad-ocsp. Never print, parse or probe certificate URLs.
    static bool HasOcsp(X509Extension aia) {
        if (aia == null) return false;
        byte[] oid = { 6, 8, 43, 6, 1, 5, 5, 7, 48, 1 };
        byte[] data = aia.RawData;
        for (int i = 0; i <= data.Length - oid.Length; i++) {
            int j = 0;
            while (j < oid.Length && data[i + j] == oid[j]) j++;
            if (j == oid.Length) return true;
        }
        return false;
    }

    static void Describe(X509Chain chain, StringBuilder log) {
        int i = 0;
        foreach (var item in chain.ChainElements) {
            var ext = item.Certificate.Extensions;
            log.Append("Chain[" + i++ + "] CRL=" + (ext["2.5.29.31"] != null)
                + " OCSP=" + HasOcsp(ext["1.3.6.1.5.5.7.1.1"]) + " status=");
            if (item.ChainElementStatus.Length == 0) log.Append("OK");
            foreach (var state in item.ChainElementStatus) log.Append(state.Status + " ");
            log.AppendLine();
        }
    }

    static bool Verify(X509Chain chain, SslPolicyErrors errors, StringBuilder log) {
        log.AppendLine("TLS policy errors=" + errors);
        if (chain == null || chain.ChainElements.Count == 0) return false;
        Describe(chain, log);
        if (errors != SslPolicyErrors.None || chain.ChainStatus.Length != 0) return false;
        // Check the same peer with explicit whole-chain online revocation.
        // ExtraStore supplies intermediates, never additional trusted roots.
        using (var full = new X509Chain()) {
            var policy = full.ChainPolicy;
            policy.RevocationMode = X509RevocationMode.Online;
            policy.RevocationFlag = X509RevocationFlag.EntireChain;
            policy.VerificationFlags = X509VerificationFlags.NoFlag;
            policy.UrlRetrievalTimeout = TimeSpan.FromSeconds(12);
            policy.ApplicationPolicy.Add(new System.Security.Cryptography.Oid("1.3.6.1.5.5.7.3.1"));
            for (int i = 1; i < chain.ChainElements.Count; i++)
                policy.ExtraStore.Add(chain.ChainElements[i].Certificate);
            bool ok = full.Build(chain.ChainElements[0].Certificate);
            log.AppendLine("EntireChain online=" + ok);
            Describe(full, log);
            return ok && full.ChainStatus.Length == 0 && full.ChainElements.Count > 0;
        }
    }

    static int Status(Stream stream, string request, bool tunnel) {
        byte[] data = Encoding.ASCII.GetBytes(request);
        stream.Write(data, 0, data.Length);
        stream.Flush();
        var line = new StringBuilder();
        int status = 0;
        for (int n = 0; n < 32768; n++) {
            int b = stream.ReadByte();
            if (b < 0) throw new EndOfStreamException();
            if (b == 13) continue;
            if (b != 10) { line.Append((char)b); continue; }
            if (status == 0) {
                var match = Regex.Match(line.ToString(), @"^HTTP/1\.[01] ([1-5][0-9]{2})( |$)");
                if (!match.Success) throw new InvalidDataException();
                status = Int32.Parse(match.Groups[1].Value);
                if (!tunnel || status != 200) return status;
            } else if (line.Length == 0) return status;
            line.Clear();
        }
        throw new InvalidDataException();
    }

    public static int Run(string folder, StringBuilder log, bool assetHost) {
        string stage = "configuration";
        try {
            string host = assetHost ? "release-assets.githubusercontent.com" : "github.com";
            log.AppendLine("Public destination=" + host);
            Uri proxy = Route(folder, log, host);
            stage = proxy == null ? "initial TCP" : "proxy TCP";
            using (var tcp = new TcpClient()) {
                if (!tcp.ConnectAsync(proxy == null ? host : proxy.DnsSafeHost, proxy == null ? 443 : proxy.Port).Wait(12000))
                    throw new TimeoutException();
                tcp.ReceiveTimeout = tcp.SendTimeout = 15000;
                Stream stream = tcp.GetStream();
                if (proxy != null) {
                    stage = "proxy CONNECT";
                    int status = Status(stream, "CONNECT " + host + ":443 HTTP/1.1\r\nHost: " + host + ":443\r\n\r\n", true);
                    log.AppendLine("Proxy CONNECT=" + status + (status == 407 ? " authentication required (no credentials sent)" : ""));
                    if (status != 200) return 1;
                }
                stage = "initial TLS";
                log.AppendLine("Initial TLS: hostname + chain + online revocation; CRL/OCSP indicate published information only");
                bool sawChain = false;
                using (var tls = new SslStream(stream, false,
                    (s, cert, chain, errors) => {
                        sawChain = chain != null && chain.ChainElements.Count > 0;
                        return Verify(chain, errors, log);
                    },
                    (s, h, local, remote, issuers) => null)) {
                    try { tls.AuthenticateAsClient(host, new X509CertificateCollection(), SslProtocols.None, true); }
                    finally { if (!sawChain) log.AppendLine("Chain unavailable"); }
                    if (assetHost) {
                        log.AppendLine("Asset TLS verified (no HTTP request)");
                        return 0;
                    }
                    stage = "initial HTTP";
                    int code = Status(tls, "GET " + Manifest + " HTTP/1.1\r\nHost: " + host
                        + "\r\nUser-Agent: Herdr-CN-Diagnostics\r\nConnection: close\r\n\r\n", false);
                    log.AppendLine("Initial HTTP=" + code + " (redirects not followed)");
                    return code >= 200 && code < 400 ? 0 : 1;
                }
            }
        } catch (Exception ex) {
            Exception cause = ex.GetBaseException();
            log.AppendLine("Stopped at " + stage + ": " + cause.GetType().Name + " 0x" + cause.HResult.ToString("X8"));
            return stage == "configuration" ? 2 : 1;
        }
    }
}
'@
    }
    $report = New-Object System.Text.StringBuilder
    $result = [HerdrUpdateProbeV3]::Run($ProfileDir, $report, $AssetHost.IsPresent)
    Write-Output $report.ToString().TrimEnd()
    exit $result
} catch {
    Write-Output 'Diagnostic unavailable. Check Windows PowerShell 5.1 or PowerShell 7, local profile and Add-Type support.'
    exit 2
}
