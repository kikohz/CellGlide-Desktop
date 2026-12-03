using System.Collections.ObjectModel;
using System.Text.Json;
using CellGlide.Core.Dispatch;
using CellGlide.Core.Models;

namespace CellGlide.Core.ViewModels;

/// <summary>
/// The destination map page. It listens to the core only between <see cref="Start"/> and <see cref="Stop"/>
/// (the core sends frames only then too). <see cref="Rows"/> is updated in place by place id.
/// </summary>
public sealed class MapViewModel : CoreViewModel
{
    /// <summary>Before the first frame: a phase that shows no list, no progress and no message (see <see cref="Start"/>).</summary>
    const MapPhase Blank = MapPhase.NotConnected;

    MapPhase _phase = Blank;
    float? _progress;
    string _title = "";
    string _exitsTitle = "";
    string _servicesTitle = "";
    IReadOnlyList<ExitRowView> _exits = [];
    IReadOnlyList<string> _notes = [];
    string? _message;
    string? _detail;
    string? _retry;
    string _credit = "";
    string _creditUrl = "";
    string _webviewMissing = "";

    public MapViewModel(EventHub hub)
        : base(hub)
    {
    }

    /// <summary>The globe's data for every frame: <see cref="GlobeData"/> as JSON (snake_case, as the core writes it).</summary>
    public event Action<string>? GlobeJson;

    /// <summary>
    /// A new run starts (<see cref="Start"/>): the last one's globe data, highlight and focus must not be shown or
    /// sent to a page again (GlobeLink.ForgetPlaces).
    /// </summary>
    public event Action? GlobeCleared;

    /// <summary>The page asks the globe to emphasise this place (null: none). Nothing is sent to the core.</summary>
    public event Action<string?>? HighlightRequested;

    /// <summary>The page asks the globe to turn to this place (a row was clicked). Nothing is sent to the core.</summary>
    public event Action<string>? FocusRequested;

    public MapPhase Phase
    {
        get => _phase;
        private set => SetProperty(ref _phase, value);
    }

    /// <summary>0 to 1 while <see cref="MapPhase.Loading"/>, otherwise null.</summary>
    public float? Progress
    {
        get => _progress;
        private set => SetProperty(ref _progress, value);
    }

    public string Title
    {
        get => _title;
        private set => SetProperty(ref _title, value);
    }

    public string ExitsTitle
    {
        get => _exitsTitle;
        private set => SetProperty(ref _exitsTitle, value);
    }

    public string ServicesTitle
    {
        get => _servicesTitle;
        private set => SetProperty(ref _servicesTitle, value);
    }

    public IReadOnlyList<ExitRowView> Exits
    {
        get => _exits;
        private set => SetProperty(ref _exits, value);
    }

    /// <summary>The frame's idle note and since note, those that are present, in that order.</summary>
    public IReadOnlyList<string> Notes
    {
        get => _notes;
        private set => SetProperty(ref _notes, value);
    }

    public string? Message
    {
        get => _message;
        private set => SetProperty(ref _message, value);
    }

    public string? Detail
    {
        get => _detail;
        private set => SetProperty(ref _detail, value);
    }

    /// <summary>The Try Again button's text, or null for no button.</summary>
    public string? Retry
    {
        get => _retry;
        private set => SetProperty(ref _retry, value);
    }

    public string Credit
    {
        get => _credit;
        private set => SetProperty(ref _credit, value);
    }

    public string CreditUrl
    {
        get => _creditUrl;
        private set => SetProperty(ref _creditUrl, value);
    }

    /// <summary>What stands in the globe's place when the WebView2 runtime is missing (empty before the first frame).</summary>
    public string WebviewMissing
    {
        get => _webviewMissing;
        private set => SetProperty(ref _webviewMissing, value);
    }

    /// <summary>The places, in the frame's order; an item keeps its identity while its id is in the frames.</summary>
    public ObservableCollection<MapRowItem> Rows { get; } = [];

    /// <summary>
    /// The page opened (or Try Again): forget the last run's frame, listen, then ask the core for frames. Until the
    /// first one comes the page shows nothing stale: no rows, no notes, no message, no exit location, no globe data.
    /// </summary>
    public void Start()
    {
        Rows.Clear();
        Phase = Blank;
        Progress = null;
        Notes = [];
        Message = null;
        Detail = null;
        Retry = null;
        Exits = [.. Exits.Select(e => e with { Location = null })];
        GlobeCleared?.Invoke();
        Hub.MapProgress -= OnProgress;
        Hub.MapProgress += OnProgress;
        _ = RunAsync(new MapStartCommand());
    }

    /// <summary>The page closed: stop listening, then tell the core.</summary>
    public void Stop()
    {
        Hub.MapProgress -= OnProgress;
        _ = RunAsync(new MapStopCommand());
    }

    /// <summary>Hands the place to the globe's highlight; the core is not involved.</summary>
    public void Highlight(string? id) => HighlightRequested?.Invoke(id);

    /// <summary>Hands the clicked place to the globe, which turns to it; the core is not involved.</summary>
    public void Focus(string id) => FocusRequested?.Invoke(id);

    void OnProgress(MapView view)
    {
        Phase = view.Phase;
        Progress = view.Progress;
        Title = view.Title;
        ExitsTitle = view.ExitsTitle;
        ServicesTitle = view.ServicesTitle;
        Exits = view.Exits;
        Notes = [.. new[] { view.IdleNote, view.SinceNote }.OfType<string>()];
        Message = view.Message;
        Detail = view.Detail;
        Retry = view.Retry;
        Credit = view.Credit;
        CreditUrl = view.CreditUrl;
        WebviewMissing = view.WebviewMissing;
        // A Loading frame with no places (only while the location data downloads) leaves the list as it is.
        if (view.Phase != MapPhase.Loading || view.Rows.Count > 0)
        {
            ApplyRows(view.Rows);
        }
        GlobeJson?.Invoke(JsonSerializer.Serialize(view.Globe, CoreJsonContext.Default.GlobeData));
    }

    void ApplyRows(IReadOnlyList<PlaceRowView> frame)
    {
        // The first row of an id wins if a frame ever repeats one.
        var wanted = new Dictionary<string, PlaceRowView>();
        var order = new List<string>();
        foreach (var row in frame)
        {
            if (wanted.TryAdd(row.Id, row))
            {
                order.Add(row.Id);
            }
        }
        for (var i = Rows.Count - 1; i >= 0; i--)
        {
            if (!wanted.ContainsKey(Rows[i].Id))
            {
                Rows.RemoveAt(i);
            }
        }
        var have = Rows.ToDictionary(r => r.Id);
        for (var i = 0; i < order.Count; i++)
        {
            var row = wanted[order[i]];
            if (have.TryGetValue(row.Id, out var item))
            {
                item.Update(row);
                if (!ReferenceEquals(Rows[i], item))
                {
                    Rows.Move(Rows.IndexOf(item), i);
                }
            }
            else
            {
                Rows.Insert(i, new MapRowItem(row));
            }
        }
    }
}
