using System.Text.Json;
using System.Text.Json.Nodes;
using CellGlide.Core.Dispatch;
using CellGlide.Core.Models;
using CellGlide.Core.ViewModels;

namespace CellGlide.Tests;

public class MapViewModelTests
{
    static (FakeCore Core, MapViewModel Map) Fake()
    {
        var core = new FakeCore();
        return (core, new MapViewModel(new EventHub(core, new InlineDispatcher())));
    }

    static MapView Frame(string fixture) => Assert.IsType<MapProgressEvent>(Samples.Event(fixture)).View;

    static PlaceRowView Row(string id, string bytes = "1 KB", bool active = true) =>
        new(id, "Svc " + id, "sub", bytes, "S", "#112233", active);

    static MapProgressEvent WithRows(MapView template, params PlaceRowView[] rows) =>
        new(template with { Phase = MapPhase.Live, Rows = rows });

    [Fact]
    public void Map_progress_fixture_has_every_field()
    {
        var view = Frame("map_progress_live.json");
        Assert.Equal(MapPhase.Live, view.Phase);
        Assert.Null(view.Progress);
        Assert.Equal("Destination map", view.Title);
        Assert.Equal("Exits", view.ExitsTitle);
        Assert.Equal("Services", view.ServicesTitle);
        Assert.Equal(new ExitRowView("iPhone", "California, US"), Assert.Single(view.Exits));
        var row = Assert.Single(view.Rows);
        Assert.Equal("phone|microsoft|California, US", row.Id);
        Assert.Equal("Microsoft", row.Service);
        Assert.Equal("4.0 KB", row.BytesText);
        Assert.Equal("MS", row.Monogram);
        Assert.Equal("#00a4ef", row.Color);
        Assert.True(row.Active);
        Assert.Equal("IP Geolocation by DB-IP", view.Credit);
        Assert.Equal("https://db-ip.com", view.CreditUrl);
        Assert.Equal("The globe needs the Microsoft Edge WebView2 Runtime", view.WebviewMissing);
        Assert.Equal("phone", Assert.Single(view.Globe.Exits).Kind);
        Assert.Equal(2, view.Globe.Places.Count);
        Assert.Equal(312.625, view.Globe.Places[0].UploadRate);
        Assert.Equal(0.5f, Frame("map_progress_loading.json").Progress);
        Assert.Equal("Loading location data…", Frame("map_progress_loading.json").Message);
    }

    [Fact]
    public void Map_rows_update_in_place()
    {
        var (core, map) = Fake();
        var template = Frame("map_progress_live.json");
        map.Start();
        core.Raise(WithRows(template, Row("a"), Row("b"), Row("c")));
        var (a, b, c) = (map.Rows[0], map.Rows[1], map.Rows[2]);
        var changed = new List<string?>();
        a.PropertyChanged += (_, e) => changed.Add(e.PropertyName);

        // b goes first, a gets new text, c leaves, d arrives in the middle.
        core.Raise(WithRows(template, Row("b"), Row("d"), Row("a", "9 KB", false)));
        Assert.Equal(["b", "d", "a"], map.Rows.Select(r => r.Id));
        Assert.Same(b, map.Rows[0]);
        Assert.Same(a, map.Rows[2]);
        Assert.DoesNotContain(c, map.Rows);
        Assert.Equal("9 KB", a.BytesText);
        Assert.False(a.Active);
        Assert.Contains(nameof(MapRowItem.BytesText), changed);
        Assert.DoesNotContain(nameof(MapRowItem.Service), changed);
    }

    [Fact]
    public void Map_rows_do_not_reset_the_list()
    {
        var (core, map) = Fake();
        var template = Frame("map_progress_live.json");
        map.Start();
        core.Raise(WithRows(template, Row("a"), Row("b")));
        var actions = new List<System.Collections.Specialized.NotifyCollectionChangedAction>();
        map.Rows.CollectionChanged += (_, e) => actions.Add(e.Action);
        core.Raise(WithRows(template, Row("a", "2 KB"), Row("b", "3 KB")));
        Assert.Empty(actions);
    }

    [Fact]
    public void A_loading_frame_without_rows_keeps_the_list_but_changes_the_phase()
    {
        var (core, map) = Fake();
        map.Start();
        core.Raise(Samples.Event("map_progress_live.json"));
        var row = Assert.Single(map.Rows);
        core.Raise(Samples.Event("map_progress_loading.json"));
        Assert.Equal(MapPhase.Loading, map.Phase);
        Assert.Equal(0.5f, map.Progress);
        Assert.Same(row, Assert.Single(map.Rows));
        core.Raise(Samples.Event("map_progress_not_connected.json"));
        Assert.Empty(map.Rows);
    }

    [Fact]
    public void The_view_text_is_exposed()
    {
        var (core, map) = Fake();
        map.Start();
        core.Raise(Samples.Event("map_progress_live.json"));
        Assert.Equal("Destination map", map.Title);
        Assert.Equal("Exits", map.ExitsTitle);
        Assert.Equal("Services", map.ServicesTitle);
        Assert.Equal("IP Geolocation by DB-IP", map.Credit);
        Assert.Equal("https://db-ip.com", map.CreditUrl);
        Assert.Equal("The globe needs the Microsoft Edge WebView2 Runtime", map.WebviewMissing);
        Assert.Equal("California, US", Assert.Single(map.Exits).Location);
        Assert.Empty(map.Notes);
        core.Raise(Samples.Event("map_progress_idle.json"));
        var idle = Frame("map_progress_idle.json");
        Assert.Equal(new[] { idle.IdleNote, idle.SinceNote }.OfType<string>(), map.Notes);
        core.Raise(Samples.Event("map_progress_failed.json"));
        var failed = Frame("map_progress_failed.json");
        Assert.Equal(failed.Message, map.Message);
        Assert.Equal(failed.Retry, map.Retry);
    }

    /// <summary>Reopened (or Try Again): nothing of the last session shows before the new run's first frame.</summary>
    [Fact]
    public void Start_after_an_earlier_session_forgets_its_frame()
    {
        var (core, map) = Fake();
        var cleared = 0;
        map.GlobeCleared += () => cleared++;
        map.Start();
        Assert.Equal(1, cleared);
        core.Raise(Samples.Event("map_progress_idle.json"));
        Assert.NotEmpty(map.Rows);
        Assert.NotEmpty(map.Notes);
        Assert.NotNull(Assert.Single(map.Exits).Location);
        map.Stop();

        map.Start();
        Assert.Equal(2, cleared);
        Assert.Empty(map.Rows);
        // Not Loading (no progress bar or "Loading location data…"), and no list.
        Assert.Equal(MapPhase.NotConnected, map.Phase);
        Assert.Null(map.Progress);
        Assert.Null(map.Message);
        Assert.Null(map.Detail);
        Assert.Null(map.Retry);
        Assert.Empty(map.Notes);
        // The exit row stays (no layout jump), its place unknown again.
        Assert.Equal(new ExitRowView("iPhone", null), Assert.Single(map.Exits));
        // And the new run's frames are heard.
        core.Raise(Samples.Event("map_progress_live.json"));
        Assert.Equal(MapPhase.Live, map.Phase);
        Assert.Single(map.Rows);
    }

    [Fact]
    public void Start_and_stop_send_their_commands()
    {
        var (core, map) = Fake();
        map.Start();
        Assert.IsType<MapStartCommand>(Assert.Single(core.Sent));
        map.Stop();
        Assert.IsType<MapStopCommand>(core.Sent[1]);
    }

    [Fact]
    public void Stop_sends_map_stop_and_stops_listening()
    {
        var (core, map) = Fake();
        map.Start();
        core.Raise(Samples.Event("map_progress_live.json"));
        map.Stop();
        Assert.IsType<MapStopCommand>(core.Sent[^1]);
        var rows = map.Rows.Count;
        core.Raise(Samples.Event("map_progress_not_connected.json"));
        Assert.Equal(MapPhase.Live, map.Phase);
        Assert.Equal(rows, map.Rows.Count);
    }

    [Fact]
    public void Starting_twice_listens_once()
    {
        var (core, map) = Fake();
        var raised = 0;
        map.GlobeJson += _ => raised++;
        map.Start();
        map.Start();
        core.Raise(Samples.Event("map_progress_live.json"));
        Assert.Equal(1, raised);
    }

    [Fact]
    public void Globe_json_is_raised_per_frame()
    {
        var (core, map) = Fake();
        var got = new List<string>();
        map.GlobeJson += got.Add;
        map.Start();
        core.Raise(Samples.Event("map_progress_live.json"));
        core.Raise(Samples.Event("map_progress_loading.json"));
        Assert.Equal(2, got.Count);
        var live = JsonNode.Parse(got[0])!;
        Assert.Equal("phone", (string?)live["exits"]![0]!["kind"]);
        Assert.Equal(312.625, (double?)live["places"]![0]!["upload_rate"]);
        Assert.Equal("phone|microsoft|California, US", (string?)live["places"]![0]!["id"]);
        Assert.Empty(JsonNode.Parse(got[1])!["places"]!.AsArray());
        var again = JsonSerializer.Deserialize(got[0], CoreJsonContext.Default.GlobeData);
        Assert.Equal(Frame("map_progress_live.json").Globe.Places.Count, again!.Places.Count);
    }

    [Fact]
    public void Highlight_raises_an_event_and_sends_nothing()
    {
        var (core, map) = Fake();
        var got = new List<string?>();
        map.HighlightRequested += got.Add;
        map.Highlight("x");
        map.Highlight(null);
        Assert.Equal(["x", null], got);
        Assert.Empty(core.Sent);
    }
}
