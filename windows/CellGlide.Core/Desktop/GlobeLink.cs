using System.Text.Json;

namespace CellGlide.Core.Desktop;

/// <summary>
/// What the map page sends its globe (Assets\Map\globe.js) and when. The globe takes only these messages:
/// <c>{"type":"data","exits":[…],"places":[…]}</c>, <c>{"type":"highlight","id":string|null}</c> (a row hovered),
/// <c>{"type":"focus","id":string}</c> (a row clicked: the globe turns to it),
/// <c>{"type":"theme","dark":bool}</c>, <c>{"type":"motion","reduced":bool}</c> and
/// <c>{"type":"pause","paused":bool}</c>; it answers <c>{"type":"ready"}</c> once it listens. Nothing is sent
/// before that: the latest of each kind waits, and goes out on <see cref="Ready"/> (theme, motion and pause
/// first, so the first frame of data is drawn as it should look). A focus is a one-shot: only the latest one
/// asked for before ready waits, it goes out once (after the data, so the place is known) and is not sent again
/// to a page opened later.
/// </summary>
public sealed class GlobeLink
{
    /// <summary>The name WebView2 serves the app's Assets\Map folder under (.invalid: never a real host).</summary>
    public const string HostName = "map.cellglide.invalid";

    /// <summary>Everything the globe may load starts with this; every other request and navigation is refused.</summary>
    public const string Origin = "https://" + HostName + "/";

    /// <summary>The globe's page.</summary>
    public const string Page = Origin + "globe.html";

    /// <summary>
    /// The address the WebView2 navigates to: <see cref="Page"/> with its theme (<c>?dark=1</c> or <c>?dark=0</c>), so
    /// the page has its background and clear colour before it first draws, not only once <c>theme</c> arrives
    /// after ready. Later changes still come as <c>theme</c> messages.
    /// </summary>
    public static string PageFor(bool dark) => Page + "?dark=" + (dark ? "1" : "0");

    readonly Action<string> _post;
    bool _ready;
    string? _data;
    bool _highlightSet;
    string? _highlight;
    /// <summary>A click not yet delivered (before ready); null once sent.</summary>
    string? _focus;
    bool? _dark;
    bool? _reduced;
    bool? _paused;

    /// <param name="post">Sends one message (PostWebMessageAsJson).</param>
    public GlobeLink(Action<string> post) => _post = post;

    /// <summary>The page has said it is ready (since the last <see cref="Reset"/>).</summary>
    public bool IsReady => _ready;

    /// <summary>A new page (or none): nothing goes out until it is ready; what is known waits for it.</summary>
    public void Reset() => _ready = false;

    /// <summary>The page said <c>ready</c>: everything known goes out, then each change as it comes.</summary>
    public void Ready()
    {
        _ready = true;
        if (_dark is { } dark)
        {
            _post(Theme(dark));
        }
        if (_reduced is { } reduced)
        {
            _post(Motion(reduced));
        }
        if (_paused is { } paused)
        {
            _post(Pause(paused));
        }
        if (_data is { } data)
        {
            _post(data);
        }
        if (_focus is { } focus)
        {
            _focus = null;
            _post(Focus(focus));
        }
        if (_highlightSet)
        {
            _post(Highlight(_highlight));
        }
    }

    /// <summary>
    /// A new run of the map (MapViewModel.GlobeCleared): the last run's data, highlight and focus are dropped, so a
    /// page that says ready before the run's first frame gets none of them. Theme, motion and pause stay.
    /// </summary>
    public void ForgetPlaces()
    {
        _data = null;
        _focus = null;
        _highlightSet = false;
        _highlight = null;
    }

    /// <param name="globeJson">The view model's GlobeJson: <c>GlobeData</c> as a JSON object.</param>
    public void SetData(string globeJson) => Send(ref _data, Data(globeJson));

    public void SetHighlight(string? id)
    {
        _highlightSet = true;
        _highlight = id;
        if (_ready)
        {
            _post(Highlight(id));
        }
    }

    /// <summary>A row was clicked: the globe turns to that place, now, or once when the page is ready.</summary>
    public void SetFocus(string id)
    {
        if (_ready)
        {
            _post(Focus(id));
        }
        else
        {
            _focus = id;
        }
    }

    public void SetTheme(bool dark) => Send(ref _dark, dark, Theme);

    public void SetMotion(bool reduced) => Send(ref _reduced, reduced, Motion);

    public void SetPause(bool paused) => Send(ref _paused, paused, Pause);

    void Send(ref string? latest, string message)
    {
        latest = message;
        if (_ready)
        {
            _post(message);
        }
    }

    void Send(ref bool? latest, bool value, Func<bool, string> message)
    {
        // Only a change goes out: the same value has been sent already, or waits for Ready.
        if (latest == value)
        {
            return;
        }
        latest = value;
        if (_ready)
        {
            _post(message(value));
        }
    }

    /// <summary><c>{"type":"data",…}</c>: the GlobeData object with the type put first.</summary>
    public static string Data(string globeJson)
    {
        var json = globeJson.Trim();
        if (json.Length < 2 || json[0] != '{' || json[^1] != '}')
        {
            throw new ArgumentException("GlobeData must be a JSON object", nameof(globeJson));
        }
        var rest = json[1..].TrimStart();
        return rest == "}" ? """{"type":"data"}""" : """{"type":"data",""" + rest;
    }

    public static string Highlight(string? id) =>
        id is null ? """{"type":"highlight","id":null}""" : """{"type":"highlight","id":""" + Quote(id) + "}";

    public static string Focus(string id) => """{"type":"focus","id":""" + Quote(id) + "}";

    public static string Theme(bool dark) => """{"type":"theme","dark":""" + Bool(dark) + "}";

    public static string Motion(bool reduced) => """{"type":"motion","reduced":""" + Bool(reduced) + "}";

    public static string Pause(bool paused) => """{"type":"pause","paused":""" + Bool(paused) + "}";

    /// <summary>The page's message (WebMessageAsJson) is <c>{"type":"ready"}</c>; anything else, or not JSON, is not.</summary>
    public static bool IsReadyMessage(string? json)
    {
        if (string.IsNullOrEmpty(json))
        {
            return false;
        }
        try
        {
            using var doc = JsonDocument.Parse(json);
            return doc.RootElement.ValueKind == JsonValueKind.Object
                && doc.RootElement.TryGetProperty("type", out var type)
                && type.ValueKind == JsonValueKind.String
                && type.GetString() == "ready";
        }
        catch (JsonException)
        {
            return false;
        }
    }

    /// <summary>A request or navigation the globe's WebView2 lets through: only <see cref="Origin"/> and below.</summary>
    public static bool Allowed(string? uri) => uri is not null && uri.StartsWith(Origin, StringComparison.Ordinal);

    static string Bool(bool value) => value ? "true" : "false";

    static string Quote(string text) => "\"" + JsonEncodedText.Encode(text).ToString() + "\"";

    /// <summary>The globe's background as WinUI wants it (0–255), from the Mac's colours.</summary>
    public static (byte R, byte G, byte B) Background(bool dark) =>
        dark ? (Channel(0.035), Channel(0.035), Channel(0.045)) : (Channel(0.961), Channel(0.961), Channel(0.969));

    static byte Channel(double value) => (byte)Math.Round(value * 255, MidpointRounding.AwayFromZero);

    /// <summary>The globe's side in the wide layout (spec §3.1): <c>max(160, min(height − 84, (width − 72) × 0.56))</c>.</summary>
    public static double WideSide(double width, double height) => Math.Max(160, Math.Min(height - 84, (width - 72) * 0.56));

    /// <summary>The globe's side in the narrow layout (the Mac's): <c>max(160, min(width − 48, 300))</c>.</summary>
    public static double NarrowSide(double width) => Math.Max(160, Math.Min(width - 48, 300));

    /// <summary>The page is laid out side by side from this width on; narrower, one above the other.</summary>
    public const double WideFrom = 600;
}
