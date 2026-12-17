using System.Diagnostics;
using CellGlide.App.Hosting;
using CellGlide.Core.Models;
using CellGlide.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.System;

namespace CellGlide.App.Shell;

/// <summary>
/// The "New version" dialog, in the main window only (the panel's row opens the window, then this): the DLL's
/// sentence, the install command with Copy, its note, the changelog and download links, and the DLL's Close and
/// Skip This Version. Every text is the <see cref="UpdateDialogView"/>'s. It opens only when the user asks (the
/// overview's InfoBar, the panel's row, About's line) or when their own check found a new version; one at a time.
/// </summary>
public static class UpdateDialog
{
    static bool _open;

    /// <summary>Shows <paramref name="view"/> in <paramref name="root"/>; nothing while it is already open.</summary>
    public static async Task ShowAsync(UpdateViewModel update, UpdateDialogView view, XamlRoot root)
    {
        if (_open)
        {
            return;
        }
        _open = true;
        try
        {
            var dialog = new ContentDialog
            {
                XamlRoot = root,
                Title = view.Title,
                Content = Body(view),
                CloseButtonText = view.Close,
                SecondaryButtonText = view.Skip,
                DefaultButton = ContentDialogButton.Close,
            };
            AutomationProperties.SetName(dialog, view.Title);
            if (await Dialogs.ShowAsync(dialog) == ContentDialogResult.Secondary)
            {
                // The DLL then sends an update without the reminder: the InfoBar and the panel's row go.
                await update.SkipCommand.ExecuteAsync(null);
            }
        }
        catch (Exception e)
        {
            Debug.WriteLine("CellGlide: the update dialog failed: " + e);
        }
        finally
        {
            _open = false;
        }
    }

    static StackPanel Body(UpdateDialogView view)
    {
        var body = new StackPanel { Spacing = 12 };
        body.Children.Add(new TextBlock { Text = view.Body, FontSize = 14, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });

        // The install command, as Diagnostics' fixes show one: Consolas, selectable, with Copy beside it.
        var command = new TextBlock
        {
            Text = view.Command,
            FontFamily = new FontFamily("Consolas"),
            FontSize = 12,
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
            VerticalAlignment = VerticalAlignment.Center,
        };
        var copy = new Button { Padding = new Thickness(8, 2, 8, 3), VerticalAlignment = VerticalAlignment.Center };
        // The button's name is its own text; LabeledBy ties it to the command it copies.
        AutomationProperties.SetLabeledBy(copy, command);
        AutomationProperties.SetLiveSetting(copy, AutomationLiveSetting.Polite);
        CopyFeedback? feedback = null;
        void Label()
        {
            var label = feedback?.Copied is null ? view.Copy : L.T("common.copied");
            copy.Content = label;
            AutomationProperties.SetName(copy, label);
        }
        feedback = new CopyFeedback(Label);
        Label();
        copy.Click += (_, _) => feedback.Copy(view.Command, copy);
        var row = new Grid { ColumnSpacing = 8 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.Children.Add(command);
        Grid.SetColumn(copy, 1);
        row.Children.Add(copy);
        body.Children.Add(new Border
        {
            Style = Show.ThemeStyle("RowBorder"),
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(6),
            Padding = new Thickness(10, 6, 6, 6),
            Child = row,
        });

        body.Children.Add(new TextBlock { Text = view.Note, FontSize = 12, TextWrapping = TextWrapping.Wrap, Style = Show.ThemeStyle("SecondaryText") });

        var links = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4, Margin = new Thickness(-12, 0, 0, 0) };
        links.Children.Add(Link(view.ChangelogLabel, view.ChangelogUrl));
        links.Children.Add(Link(view.DownloadLabel, view.DownloadUrl));
        body.Children.Add(links);
        return body;
    }

    /// <summary>The DLL's label; opens the DLL's link in the default browser (the link is the help text).</summary>
    static HyperlinkButton Link(string label, string url)
    {
        var link = new HyperlinkButton { Content = label, FontSize = 13 };
        AutomationProperties.SetHelpText(link, url);
        link.Click += async (_, _) =>
        {
            if (!Uri.TryCreate(url, UriKind.Absolute, out var uri))
            {
                return;
            }
            try
            {
                await Launcher.LaunchUriAsync(uri);
            }
            catch (Exception e)
            {
                Debug.WriteLine("CellGlide: opening an update link failed: " + e);
            }
        };
        return link;
    }
}
