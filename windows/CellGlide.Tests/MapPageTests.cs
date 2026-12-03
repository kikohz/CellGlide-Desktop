using System.Runtime.InteropServices;
using System.Text.Json;
using CellGlide.Core.Desktop;
using CellGlide.Core.Models;

namespace CellGlide.Tests;

/// <summary>
/// Task 9: the globe's files reach the App's build output, the messages the page sends the globe, when it
/// sends them, which requests the WebView2 lets through, and the page's lockdown as written in its source.
/// </summary>
public class MapPageTests
{
    static readonly string[] MapAssets = ["globe.html", "globe.js", "globe-map.png", "cobe-LICENSE.txt"];

    /// <summary>
    /// The App's build output for this test run's configuration and this machine's architecture has
    /// Assets\Map\globe.html, globe.js and globe-map.png (and COBE's license), byte for byte the sources'.
    /// check-windows-core.ps1 builds the solution before it runs the tests.
    /// </summary>
    [Fact]
    public void map_assets_are_copied()
    {
        var configuration = AppContext.BaseDirectory.Contains($"{Path.DirectorySeparatorChar}Release{Path.DirectorySeparatorChar}", StringComparison.OrdinalIgnoreCase)
            ? "Release"
            : "Debug";
        var rid = RuntimeInformation.OSArchitecture == Architecture.Arm64 ? "win-arm64" : "win-x64";
        var bin = Path.Combine(AppSources.AppDir, "bin", configuration);
        Assert.True(Directory.Exists(bin), $"{bin}: build windows/CellGlide.sln first");
        var outputs = Directory.EnumerateDirectories(bin, rid, SearchOption.AllDirectories)
            .Where(dir => File.Exists(Path.Combine(dir, "CellGlide.exe")))
            .Where(dir => !dir.Split(Path.DirectorySeparatorChar).Any(part => part is "publish" or "native"))
            .ToList();
        Assert.NotEmpty(outputs);
        var source = Path.Combine(AppSources.AppDir, "Assets", "Map");
        foreach (var output in outputs)
        {
            foreach (var name in MapAssets)
            {
                var copied = Path.Combine(output, "Assets", "Map", name);
                Assert.True(File.Exists(copied), copied);
                Assert.Equal(File.ReadAllBytes(Path.Combine(source, name)), File.ReadAllBytes(copied));
            }
        }
    }

    [Fact]
    public void Messages_have_the_globes_shape()
    {
        Assert.Equal("""{"type":"data","exits":[],"places":[]}""", GlobeLink.Data("""{"exits":[],"places":[]}"""));
        Assert.Equal("""{"type":"data"}""", GlobeLink.Data("{}"));
        Assert.Throws<ArgumentException>(() => GlobeLink.Data("[]"));
        Assert.Equal("""{"type":"highlight","id":null}""", GlobeLink.Highlight(null));
        Assert.Equal("""{"type":"highlight","id":"phone|microsoft|California, US"}""", GlobeLink.Highlight("phone|microsoft|California, US"));
        Assert.Equal("""{"type":"theme","dark":true}""", GlobeLink.Theme(true));
        Assert.Equal("""{"type":"theme","dark":false}""", GlobeLink.Theme(false));
        Assert.Equal("""{"type":"motion","reduced":true}""", GlobeLink.Motion(true));
        Assert.Equal("""{"type":"pause","paused":false}""", GlobeLink.Pause(false));
        // An id with quotes, backslashes and non-ASCII text is still one JSON string.
        var odd = "a\"b\\c\u00e9\n";
        using var doc = JsonDocument.Parse(GlobeLink.Highlight(odd));
        Assert.Equal(odd, doc.RootElement.GetProperty("id").GetString());
    }

    [Fact]
    public void The_view_models_globe_json_becomes_a_data_message()
    {
        // As MapViewModel raises GlobeJson.
        var globe = Assert.IsType<MapProgressEvent>(Samples.Event("map_progress_live.json")).View.Globe;
        var data = JsonSerializer.Serialize(globe, CoreJsonContext.Default.GlobeData);
        using var message = JsonDocument.Parse(GlobeLink.Data(data));
        Assert.Equal("data", message.RootElement.GetProperty("type").GetString());
        Assert.Equal(JsonValueKind.Array, message.RootElement.GetProperty("exits").ValueKind);
        Assert.Equal(2, message.RootElement.GetProperty("places").GetArrayLength());
        Assert.True(message.RootElement.GetProperty("places")[0].TryGetProperty("upload_rate", out _));
    }

    [Fact]
    public void Nothing_is_sent_before_ready_and_the_latest_goes_out_then()
    {
        var sent = new List<string>();
        var link = new GlobeLink(sent.Add);
        link.SetData("""{"exits":[],"places":[1]}""");
        link.SetData("""{"exits":[],"places":[2]}""");
        link.SetTheme(false);
        link.SetTheme(true);
        link.SetMotion(true);
        link.SetPause(false);
        link.SetHighlight("x");
        Assert.Empty(sent);
        link.Ready();
        Assert.Equal(
        [
            GlobeLink.Theme(true),
            GlobeLink.Motion(true),
            GlobeLink.Pause(false),
            """{"type":"data","exits":[],"places":[2]}""",
            GlobeLink.Highlight("x"),
        ], sent);
        sent.Clear();
        link.SetTheme(true);
        Assert.Empty(sent);
        link.SetTheme(false);
        link.SetHighlight(null);
        Assert.Equal([GlobeLink.Theme(false), GlobeLink.Highlight(null)], sent);

        // A new page (the WebView2 was closed and made again): it waits for its own ready, then gets it all.
        sent.Clear();
        link.Reset();
        link.SetData("""{"exits":[],"places":[]}""");
        link.SetMotion(false);
        Assert.Empty(sent);
        link.Ready();
        Assert.Equal(
        [
            GlobeLink.Theme(false),
            GlobeLink.Motion(false),
            GlobeLink.Pause(false),
            """{"type":"data","exits":[],"places":[]}""",
            GlobeLink.Highlight(null),
        ], sent);
    }

    [Fact]
    public void Only_ready_is_ready()
    {
        Assert.True(GlobeLink.IsReadyMessage("""{"type":"ready"}"""));
        Assert.False(GlobeLink.IsReadyMessage("""{"type":"Ready"}"""));
        Assert.False(GlobeLink.IsReadyMessage(""""ready""""));
        Assert.False(GlobeLink.IsReadyMessage("""{"type":1}"""));
        Assert.False(GlobeLink.IsReadyMessage("not json"));
        Assert.False(GlobeLink.IsReadyMessage(null));
    }

    [Fact]
    public void Only_the_globes_own_origin_is_allowed()
    {
        Assert.True(GlobeLink.Allowed("https://map.cellglide.invalid/globe.html"));
        Assert.True(GlobeLink.Allowed("https://map.cellglide.invalid/globe-map.png"));
        foreach (var uri in new[]
        {
            "https://map.cellglide.invalid.example.com/globe.html",
            "https://map.cellglide.invalid",
            "http://map.cellglide.invalid/globe.html",
            "https://MAP.cellglide.invalid/globe.html",
            "https://db-ip.com/",
            "https://fonts.googleapis.com/css",
            "about:blank",
            "data:text/html,x",
            "file:///C:/Windows/win.ini",
            "",
        })
        {
            Assert.False(GlobeLink.Allowed(uri), uri);
        }
        Assert.False(GlobeLink.Allowed(null));
    }

    [Fact]
    public void Layout_and_background_follow_the_spec()
    {
        // max(160, min(height − 84, (width − 72) × 0.56))
        Assert.Equal(400, GlobeLink.WideSide(1000, 484));
        Assert.Equal((800 - 72) * 0.56, GlobeLink.WideSide(800, 1000), 9);
        Assert.Equal(160, GlobeLink.WideSide(600, 200));
        Assert.Equal(300, GlobeLink.NarrowSide(590));
        Assert.Equal(160, GlobeLink.NarrowSide(150));
        Assert.Equal(600, GlobeLink.WideFrom);
        Assert.Equal(((byte)9, (byte)9, (byte)11), GlobeLink.Background(dark: true));
        Assert.Equal(((byte)245, (byte)245, (byte)247), GlobeLink.Background(dark: false));
    }

    /// <summary>The page's WebView2 settings, as its source writes them (the App is not referenced by the tests).</summary>
    [Fact]
    public void The_webview_is_locked_down()
    {
        var page = File.ReadAllText(Path.Combine(AppSources.AppDir, "Pages", "MapPage.xaml.cs"));
        foreach (var line in new[]
        {
            "settings.AreDevToolsEnabled = false;",
            "settings.AreDefaultContextMenusEnabled = false;",
            "settings.IsZoomControlEnabled = false;",
            "settings.IsPinchZoomEnabled = false;",
            "settings.IsStatusBarEnabled = false;",
            "settings.IsGeneralAutofillEnabled = false;",
            "settings.IsPasswordAutosaveEnabled = false;",
            "AdditionalBrowserArguments = \"--disk-cache-size=1\"",
            "\"CellGlide\", \"WebView2\")",
            "CoreWebView2HostResourceAccessKind.DenyCors",
            "core.AddWebResourceRequestedFilter(\"*\", CoreWebView2WebResourceContext.All);",
            "core.NavigationStarting +=",
            "core.FrameNavigationStarting +=",
            "core.WebResourceRequested +=",
            "web.Close();",
        })
        {
            Assert.Contains(line, page);
        }
        // Navigations (the page's and its frames') and resource requests all refuse through GlobeLink.Allowed.
        Assert.Equal(3, System.Text.RegularExpressions.Regex.Matches(page, @"GlobeLink\.Allowed\(").Count);
        Assert.Contains("GlobeLink.Allowed(e.Request.Uri)", page);
        // The page loads nothing from anywhere else.
        var html = File.ReadAllText(Path.Combine(AppSources.AppDir, "Assets", "Map", "globe.html"));
        var js = File.ReadAllText(Path.Combine(AppSources.AppDir, "Assets", "Map", "globe.js"));
        foreach (var text in new[] { html, js })
        {
            Assert.DoesNotContain("http://", text);
            Assert.DoesNotContain("//cdn", text);
            Assert.DoesNotContain("fetch(", text);
            Assert.DoesNotContain("XMLHttpRequest", text);
            Assert.DoesNotContain("localStorage", text);
        }
        Assert.DoesNotContain("https://", html);
        Assert.Contains("default-src 'none'", html);
        Assert.Contains("移植自 CellProxy 2ef3edc", js);
    }

    /// <summary>The globe's numbers are the Mac's (constraints: globe).</summary>
    [Fact]
    public void Globe_constants_are_the_macs()
    {
        var js = File.ReadAllText(Path.Combine(AppSources.AppDir, "Assets", "Map", "globe.js"));
        foreach (var constant in new[]
        {
            "const ARC_HEIGHT = 0.28, ELEVATION = 0.02;",
            "const SCALE = 1.1;",
            "const BLUE = [0.25, 0.55, 1], GREEN = [0.3, 0.85, 0.5];",
            "const DARK_BACKGROUND = [0.035, 0.035, 0.045];",
            "const LIGHT_BACKGROUND = [0.961, 0.961, 0.969];",
            "const HIGHLIGHT_WIDTH = 1.6, DIMMED = 0.35;",
            "const FPS = 30, DRAG_FPS = 60;",
        })
        {
            Assert.Contains(constant, js);
        }
    }
}
