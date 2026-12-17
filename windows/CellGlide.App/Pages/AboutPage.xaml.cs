using System.ComponentModel;
using System.Diagnostics;
using CellGlide.App.Hosting;
using CellGlide.App.Shell;
using CellGlide.Core.Models;
using CellGlide.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.System;

namespace CellGlide.App.Pages;

/// <summary>
/// About (cg-gui pages/about.rs) over <see cref="AboutViewModel"/>: asks the DLL the first time the page shows
/// (and again only if that failed) for the version, the Telegram link and the licenses, and shows them as they
/// are. Telegram opens the DLL's link in the default browser; View opens <see cref="LicensesDialog"/>; Quit is
/// the app's own quit (tray icon away, windows hidden, tests cancelled and the DLL stopped, then exit).
/// Under the version, the update check's line (a link to the update dialog while a new version is available) and
/// Check for Updates, off while a check runs; the dialog a check asks for is the main window's.
/// </summary>
public sealed partial class AboutPage : Page
{
    readonly AboutViewModel _about;
    readonly UpdateViewModel _update;
    readonly CopyFeedback _copy;
    bool _dialogOpen;

    public AboutPage(AboutViewModel about, UpdateViewModel update)
    {
        _about = about;
        _update = update;
        _copy = new CopyFeedback(Render);
        InitializeComponent();
        Icon.Source = new BitmapImage(new Uri(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon-128.png")));
        about.PropertyChanged += OnChanged;
        about.LoadCommand.PropertyChanged += OnChanged;
        update.PropertyChanged += OnChanged;
        update.CheckCommand.PropertyChanged += OnChanged;
        Loaded += (_, _) =>
        {
            Show.Changed -= Render;
            Show.Changed += Render;
            // The first time the page shows (and again after a failed try).
            if (_about.About is null && !_about.LoadCommand.IsRunning)
            {
                _ = _about.LoadCommand.ExecuteAsync(null);
            }
            Render();
        };
        Unloaded += (_, _) => Show.Changed -= Render;
        Show.AnnounceChanges(ErrorLine);
        Show.AnnounceChanges(UpdateText);
        Render();
    }

    void OnChanged(object? sender, PropertyChangedEventArgs e) => Render();

    void Render()
    {
        var about = _about.About;
        var error = _about.Error ?? _update.Error;
        ErrorLine.Text = error ?? "";
        ErrorLine.Foreground = Show.Brush(Tone.Red);
        ErrorLine.Visibility = Show.Visible(error);

        // The update check's line (empty before the first check: then only the button), a link while a new version is available.
        var update = _update.View;
        var line = update?.About ?? "";
        var available = update?.Dialog is not null;   // a newer version is known, whatever a later check did
        UpdateRow.Visibility = Show.Visible(update);
        UpdateText.Text = available ? "" : line;
        UpdateText.Visibility = Show.Visible(available ? "" : line);
        UpdateLink.Content = available ? line : "";
        AutomationProperties.SetName(UpdateLink, available ? line : "");
        UpdateLink.Visibility = Show.Visible(available && line.Length > 0);
        CheckUpdatesButton.Content = update?.CheckLabel ?? "";
        var checking = _update.CheckCommand.IsRunning || update?.Phase == UpdatePhase.Checking;

        VersionText.Text = about is null ? "" : L.T("about.version", "version", about.Version);
        CopyFeedback.SetLabel(CopyVersionButton, _copy.Copied is not null);
        AutomationProperties.SetHelpText(CopyVersionButton, VersionText.Text);

        // The DLL's label for the link ("t.me/cellglide"); the button opens TelegramUrl, which a screen
        // reader gets as the help text (the label is already the name).
        TelegramButton.Content = about?.TelegramLabel ?? "";
        AutomationProperties.SetHelpText(TelegramButton, about?.TelegramUrl ?? "");
        Show.SetEnabled(
            [
                (CopyVersionButton, about is not null),
                (CheckUpdatesButton, update is not null && !checking),
                (TelegramButton, about is not null),
                (ShowLicensesButton, about is not null && !_dialogOpen),
            ],
            [CopyVersionButton, UpdateLink, CheckUpdatesButton, TelegramButton, ShowLicensesButton, QuitButton]);
    }

    void OnCopyVersionClick(object sender, RoutedEventArgs e)
    {
        if (_about.About is { } about)
        {
            _copy.Copy(about.Version, CopyVersionButton);
        }
    }

    /// <summary>"Check for Updates": the DLL's check now; when it finds a new version, the main window shows the dialog.</summary>
    async void OnCheckUpdatesClick(object sender, RoutedEventArgs e)
    {
        if (_update.CheckCommand.CanExecute(null) && !_update.CheckCommand.IsRunning)
        {
            await _update.CheckCommand.ExecuteAsync(null);
        }
    }

    /// <summary>The line while a new version is available: the update dialog.</summary>
    void OnUpdateLinkClick(object sender, RoutedEventArgs e)
    {
        if (_update.View?.Dialog is { } dialog && XamlRoot is { } root)
        {
            _ = UpdateDialog.ShowAsync(_update, dialog, root);
        }
    }

    /// <summary>The DLL's link, in the default browser.</summary>
    async void OnTelegramClick(object sender, RoutedEventArgs e)
    {
        if (_about.About is not { } about || !Uri.TryCreate(about.TelegramUrl, UriKind.Absolute, out var uri))
        {
            return;
        }
        try
        {
            await Launcher.LaunchUriAsync(uri);
        }
        catch (Exception ex)
        {
            Debug.WriteLine("CellGlide: opening the Telegram link failed: " + ex);
        }
    }

    async void OnShowLicensesClick(object sender, RoutedEventArgs e)
    {
        if (_about.About is not { } about || _dialogOpen)
        {
            return;
        }
        _dialogOpen = true;
        Render();
        try
        {
            if (await Dialogs.ShowAsync(new LicensesDialog(about.Licenses) { XamlRoot = XamlRoot }) is null)
            {
                Debug.WriteLine("CellGlide: the licenses dialog could not be shown (another dialog is up)");
            }
        }
        catch (Exception ex)
        {
            // Another dialog is up: nothing is shown.
            Debug.WriteLine("CellGlide: the licenses dialog failed: " + ex);
        }
        finally
        {
            _dialogOpen = false;
            Render();
            ShowLicensesButton.Focus(FocusState.Programmatic);
        }
    }

    /// <summary>The app's own quit, as the tray's Quit does it.</summary>
    void OnQuitClick(object sender, RoutedEventArgs e) => _ = App.Current.QuitAsync();
}
