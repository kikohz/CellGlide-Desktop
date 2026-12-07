using System.Runtime.InteropServices;
using System.Text.Json;
using CellGlide.Core.Desktop;
using CellGlide.Core.Dispatch;
using CellGlide.Core.Models;
using CellGlide.Core.ViewModels;

namespace CellGlide.Tests;

/// <summary>
/// Task 9: the globe's files reach the App's build output, the messages the page sends the globe, when it
/// sends them, which requests the WebView2 lets through, and the page's lockdown as written in its source.
/// </summary>
public class MapPageTests
{
    static readonly string[] MapAssets = ["globe.html", "theme.js", "globe.js", "globe-map.png", "cobe-LICENSE.txt"];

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

    /// <summary>The view model and the link wired as MapPage wires them, with the page ready.</summary>
    static (MapViewModel Map, List<string> Sent) Wired()
    {
        var map = new MapViewModel(new EventHub(new FakeCore(), new InlineDispatcher()));
        var sent = new List<string>();
        var link = new GlobeLink(sent.Add);
        map.HighlightRequested += link.SetHighlight;
        map.FocusRequested += link.SetFocus;
        link.Ready();
        return (map, sent);
    }

    static string Source(params string[] path) => File.ReadAllText(Path.Combine([AppSources.AppDir, .. path]));

    /// <summary>A C# method's or JS function's text, from its signature to the first line that closes a block at its indent.</summary>
    static string Body(string text, string signature)
    {
        var at = text.IndexOf(signature, StringComparison.Ordinal);
        Assert.True(at >= 0, signature);
        var lineStart = text.LastIndexOf('\n', at) + 1;
        var indent = text[lineStart..at];
        var end = text.IndexOf("\n" + indent + "}", at, StringComparison.Ordinal);
        Assert.True(end > at, signature);
        return text[at..end];
    }

    /// <summary>R6: hovering a row only highlights; the globe does not turn, and keeps turning to its exit.</summary>
    [Fact]
    public void Hover_produces_only_a_highlight()
    {
        var (map, sent) = Wired();
        map.Highlight("phone|microsoft|California, US");
        map.Highlight(null);
        Assert.Equal([GlobeLink.Highlight("phone|microsoft|California, US"), GlobeLink.Highlight(null)], sent);
        Assert.DoesNotContain(sent, m => m.Contains("\"focus\"", StringComparison.Ordinal));

        var page = Source("Pages", "MapPage.xaml.cs");
        foreach (var handler in new[] { "void OnRowEntered(", "void OnRowExited(" })
        {
            var body = Body(page, handler);
            Assert.Contains("Map.Highlight(", body);
            Assert.DoesNotContain("Focus", body);
        }
        var highlight = Body(Source("Assets", "Map", "globe.js"), "function highlight(id)");
        Assert.Contains("highlighted = id;", highlight);
        Assert.DoesNotContain("focus", highlight);
        Assert.DoesNotContain("facing", highlight);
        Assert.DoesNotContain("turn(", highlight);
    }

    /// <summary>R6: a click, Enter or Space on a row (a Button) turns the globe to that place, as the Mac's row does.</summary>
    [Fact]
    public void Click_produces_a_focus()
    {
        var (map, sent) = Wired();
        map.Focus("phone|microsoft|California, US");
        Assert.Equal(["""{"type":"focus","id":"phone|microsoft|California, US"}"""], sent);

        var xaml = Source("Pages", "MapPage.xaml");
        Assert.Matches("""<Button [^>]*Click="OnRowClick"[^>]*PointerEntered="OnRowEntered""", xaml);
        var click = Body(Source("Pages", "MapPage.xaml.cs"), "void OnRowClick(");
        Assert.Contains("Map.Focus(item.Id)", click);
        Assert.DoesNotContain("Highlight", click);
        var js = Source("Assets", "Map", "globe.js");
        Assert.Contains("case 'focus':", js);
        Assert.Contains("focusPlace(message.id)", js);
        Assert.Contains("if (place) focus(place.lat, place.lon);", Body(js, "function focusPlace(id)"));
        // The ported GlobeRenderer.focus: the user's choice from now on, then turn.
        var focus = Body(js, "function focus(lat, lon)");
        Assert.Contains("facing = 'user';", focus);
        Assert.Contains("turn(lat, lon);", focus);
    }

    /// <summary>
    /// Setting a canvas's size clears it, and the opaque WebGL canvas then shows black until it is drawn again: a
    /// resize must draw in the same callback, not a frame later, or dragging the window's edge flashes a black
    /// square (seen on the 1.2.0 device check).
    /// </summary>
    [Fact]
    public void A_resize_draws_at_once()
    {
        var js = Source("Assets", "Map", "globe.js");
        var resize = Body(js, "function resize()");
        Assert.Contains("return true;", resize);
        Assert.Contains("return false;", resize);
        Assert.Contains("new ResizeObserver(() => { if (resize()) draw(); else redraw(); }).observe(canvas);", js);
        Assert.DoesNotContain("new ResizeObserver(() => { resize(); redraw(); })", js);
    }

    /// <summary>A focus is a one-shot: before ready only the latest waits and goes out once, never to a later page.</summary>
    [Fact]
    public void Focus_is_sent_once()
    {
        var sent = new List<string>();
        var link = new GlobeLink(sent.Add);
        link.SetData("""{"exits":[],"places":[]}""");
        link.SetFocus("a");
        link.SetFocus("b");
        Assert.Empty(sent);
        link.Ready();
        Assert.Equal(["""{"type":"data","exits":[],"places":[]}""", GlobeLink.Focus("b")], sent);

        // Reopened: the data again, the focus not.
        sent.Clear();
        link.Reset();
        link.Ready();
        Assert.Equal(["""{"type":"data","exits":[],"places":[]}"""], sent);

        // While ready: straight out, and not kept for a later page.
        sent.Clear();
        link.SetFocus("c");
        Assert.Equal([GlobeLink.Focus("c")], sent);
        sent.Clear();
        link.Reset();
        link.Ready();
        Assert.DoesNotContain(GlobeLink.Focus("c"), sent);

        using var doc = JsonDocument.Parse(GlobeLink.Focus("x\"y"));
        Assert.Equal("focus", doc.RootElement.GetProperty("type").GetString());
        Assert.Equal("x\"y", doc.RootElement.GetProperty("id").GetString());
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
            "AdditionalBrowserArguments = BrowserArguments",
            "\"--disk-cache-size=1 --disable-breakpad --disable-component-update --disable-background-networking\";",
            "settings.IsReputationCheckingRequired = false;",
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

    /// <summary>
    /// No dark flash in light mode: the page is opened with its theme in the address, which the request filter lets
    /// through, and the page applies it before its body is parsed and before the first draw.
    /// </summary>
    [Fact]
    public void The_page_is_opened_with_its_theme()
    {
        Assert.Equal("https://map.cellglide.invalid/globe.html?dark=1", GlobeLink.PageFor(dark: true));
        Assert.Equal("https://map.cellglide.invalid/globe.html?dark=0", GlobeLink.PageFor(dark: false));
        Assert.True(GlobeLink.Allowed(GlobeLink.PageFor(dark: true)));
        Assert.True(GlobeLink.Allowed(GlobeLink.PageFor(dark: false)));

        var page = Source("Pages", "MapPage.xaml.cs");
        Assert.Contains("Navigate(GlobeLink.PageFor(ActualTheme != ElementTheme.Light));", page);
        Assert.DoesNotContain("Navigate(GlobeLink.Page)", page);

        var html = Source("Assets", "Map", "globe.html");
        var theme = html.IndexOf("<script src=\"theme.js\"></script>", StringComparison.Ordinal);
        Assert.True(theme >= 0 && theme < html.IndexOf("<style>", StringComparison.Ordinal) && theme < html.IndexOf("<body>", StringComparison.Ordinal));
        Assert.Contains("html.light, html.light body { background: rgb(245, 245, 247); }", html);
        Assert.Contains("new URLSearchParams(location.search).get('dark') === '0' ? 'light' : 'dark'", Source("Assets", "Map", "theme.js"));
        var js = Source("Assets", "Map", "globe.js");
        // The clear colour of the first frame follows the same class; later theme messages keep it in step.
        Assert.Contains("let dark = !document.documentElement.classList.contains('light')", js);
        Assert.Contains("document.documentElement.className = dark ? 'dark' : 'light';", Body(js, "function applyBackground()"));
        Assert.Contains("case 'theme':", js);
    }

    /// <summary>A reopened page (or Try Again) gets no globe data, highlight or focus from the last run.</summary>
    [Fact]
    public void A_new_run_sends_no_stale_globe_data()
    {
        var core = new FakeCore();
        var map = new MapViewModel(new EventHub(core, new InlineDispatcher()));
        var sent = new List<string>();
        var link = new GlobeLink(sent.Add);
        // As MapPage wires them.
        map.GlobeJson += link.SetData;
        map.GlobeCleared += link.ForgetPlaces;
        map.HighlightRequested += link.SetHighlight;
        map.FocusRequested += link.SetFocus;
        link.SetTheme(false);
        map.Start();
        core.Raise(Samples.Event("map_progress_live.json"));
        map.Highlight("phone|microsoft|California, US");
        map.Focus("phone|microsoft|California, US");
        map.Stop();

        // Opened again: the run starts, then a new page says ready before the first frame.
        map.Start();
        link.Reset();
        link.Ready();
        Assert.Equal([GlobeLink.Theme(false)], sent);
        Assert.Empty(map.Rows);
        // The new run's first frame goes out as it comes.
        core.Raise(Samples.Event("map_progress_not_connected.json"));
        Assert.Equal(2, sent.Count);
        Assert.StartsWith("""{"type":"data",""", sent[1]);
        Assert.Contains("map.GlobeCleared += _link.ForgetPlaces;", Source("Pages", "MapPage.xaml.cs"));
    }

    /// <summary>A crashed globe is made again once per page open, from the page's own dispatcher, and not in a loop.</summary>
    [Fact]
    public void A_crashed_globe_is_reopened_once()
    {
        var page = Source("Pages", "MapPage.xaml.cs");
        Assert.Contains("web.CoreWebView2.ProcessFailed += (_, e) => OnProcessFailed(generation, e.ProcessFailedKind);", page);
        var failed = Body(page, "void OnProcessFailed(");
        Assert.Contains("generation != _generation", failed);
        Assert.Contains("var again = !_reopened;", failed);
        Assert.Contains("_reopened = true;", failed);
        Assert.Contains("DispatcherQueue.TryEnqueue(", failed);
        Assert.Contains("OpenGlobe();", failed);
        Assert.Contains("CloseGlobe();", failed);
        // Each page open allows one again.
        Assert.Matches(@"case RefreshChange\.Start:\s+_reopened = false;", page);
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
