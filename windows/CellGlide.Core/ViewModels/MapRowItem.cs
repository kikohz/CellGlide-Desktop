using CellGlide.Core.Models;
using CommunityToolkit.Mvvm.ComponentModel;

namespace CellGlide.Core.ViewModels;

/// <summary>
/// One place in the map's list, kept alive across frames: <see cref="MapViewModel"/> updates it with
/// <see cref="Update"/> when a later frame has the same <see cref="Id"/>, so the list item is not rebuilt.
/// </summary>
public sealed class MapRowItem : ObservableObject
{
    string _service;
    string _subtitle;
    string _bytesText;
    string _monogram;
    string _color;
    bool _active;

    public MapRowItem(PlaceRowView row)
    {
        Id = row.Id;
        _service = row.Service;
        _subtitle = row.Subtitle;
        _bytesText = row.BytesText;
        _monogram = row.Monogram;
        _color = row.Color;
        _active = row.Active;
    }

    public string Id { get; }

    public string Service
    {
        get => _service;
        private set => SetProperty(ref _service, value);
    }

    public string Subtitle
    {
        get => _subtitle;
        private set => SetProperty(ref _subtitle, value);
    }

    public string BytesText
    {
        get => _bytesText;
        private set => SetProperty(ref _bytesText, value);
    }

    public string Monogram
    {
        get => _monogram;
        private set => SetProperty(ref _monogram, value);
    }

    /// <summary>The badge's colour as <c>#rrggbb</c>.</summary>
    public string Color
    {
        get => _color;
        private set => SetProperty(ref _color, value);
    }

    public bool Active
    {
        get => _active;
        private set => SetProperty(ref _active, value);
    }

    /// <summary>Takes the new frame's values for this place (its <see cref="Id"/> is the same); only changed ones notify.</summary>
    public void Update(PlaceRowView row)
    {
        Service = row.Service;
        Subtitle = row.Subtitle;
        BytesText = row.BytesText;
        Monogram = row.Monogram;
        Color = row.Color;
        Active = row.Active;
    }
}
