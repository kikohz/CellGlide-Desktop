using CellGlide.Core.Dispatch;
using CellGlide.Core.Models;
using CommunityToolkit.Mvvm.Input;

namespace CellGlide.Core.ViewModels;

/// <summary>The update reminder: the DLL's <see cref="UpdateView"/>, a manual check and "Skip This Version".</summary>
public sealed class UpdateViewModel : CoreViewModel
{
    UpdateView? _view;

    public UpdateViewModel(EventHub hub)
        : base(hub)
    {
        hub.Update += view => View = view;
        WatchCommand = new AsyncRelayCommand(() => RunAsync(new UpdateWatchCommand()));
        CheckCommand = new AsyncRelayCommand(CheckAsync);
        SkipCommand = new AsyncRelayCommand(SkipAsync);
    }

    /// <summary>Null until the DLL has said anything.</summary>
    public UpdateView? View
    {
        get => _view;
        private set => SetProperty(ref _view, value);
    }

    public IAsyncRelayCommand WatchCommand { get; }

    public IAsyncRelayCommand CheckCommand { get; }

    /// <summary>Skips the version <see cref="View"/> shows; nothing without one.</summary>
    public IAsyncRelayCommand SkipCommand { get; }

    /// <summary>A manual check found a new version: the app shows this dialog.</summary>
    public event Action<UpdateDialogView>? DialogRequested;

    async Task CheckAsync()
    {
        if (await RunAsync(new UpdateCheckCommand()) is UpdateValue value)
        {
            // View comes from the hub's Update event (the DLL emits it before replying); the reply may be older than a newer event.
            if (value.View is { Phase: UpdatePhase.Available, Dialog: { } dialog })
            {
                DialogRequested?.Invoke(dialog);
            }
        }
    }

    async Task SkipAsync()
    {
        if (View?.Version is { } version)
        {
            await RunAsync(new UpdateSkipCommand(version));
        }
    }
}
