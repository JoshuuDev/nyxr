# Themes

![All the themes](themes.webp)

| Theme | Looks like |
| --- | --- |
| `wired` | A text-mode screen with VGA names. The one you start with |
| `dusk` | Warm violet, soft corners |
| `plain` | Neutral dark grey and a calm blue |
| `page` | Light, in book type, for long reading |
| `pitch` | True black for OLED screens |
| `beacon` | High contrast, larger type |
| `carbon` | A typed form in blue ink on yellow paper |
| `tram` | Bottle green enamel, cream letters, yellow signs |
| `porcelain` | Light. Cobalt brushwork and a vermilion seal on white glaze |
| `orchard` | Light. Green fruit crates with blackberry labels |
| `gelato` | Light. Peach and cherry, rounded |
| `print` | Large black type on white, high contrast |
| `phosphor` | A green terminal with amber warnings |
| `kiln` | Fired clay, soot and amber, with little blue light |
| `soundings` | A deep sea chart with cyan marks and orange buoys |
| `cabaret` | Velvet, gold leaf and theatre type |
| `familiar-dark` | Charcoal with violet accents |
| `familiar-light` | Cool white with indigo accents |

Open Look with Ctrl+T. Picking a theme saves it immediately. While Settings
is open, **Undo** or Ctrl+Z on Look restores the theme and light/dark choices
you had when you opened Settings. Closing Settings keeps your choice.

**Switch theme with the system** uses one theme while your desktop is light and
another while it is dark. Pick a theme to change the current one. The two
**Choose** buttons below set either one without changing the desktop.

**New theme** builds a theme from a background, a text
colour and an accent, and starts with the fonts of the theme you use. The other
colours are worked out so that everything stays readable. **Copy theme** puts a theme on
the clipboard as text, and **Paste theme** or Ctrl+V on that page adds one from a friend.
Your own themes are listed above the others, where you can edit, rename and delete them.

Themes are files, `~/.config/nyxr/themes/NAME.toml`. You can also write one by
hand. It only needs what it changes. Saved edits show up when you focus the
window again.

    base = "wired"

    [colors]
    bg = "#101418"
    accent = "#7fd1b9"

    [fonts]
    ui = "Inter, Noto Sans"
    size = 15.0

    [shape]
    radius = 6
    author_prefix = ""
    author_suffix = ""

A font can be a list; the first one you have is used. `contrast` under `[shape]`
is how readable the colours of roles are made, from 1 to 7. `message_gap`
is the space between two speakers, from 4 to 32. Every setting is listed in
[themes/page.toml](../themes/page.toml).

## Personal fonts

In Settings → Chat, choose the font for the interface, names or code.
Type part of a family name, scroll or use the arrow keys, then click or
press Enter. Escape cancels. The mark on the left shows the current choice.
Code lists only fonts marked as monospace by the system.

Each choice takes effect immediately and applies across themes and layouts.
Choose **From the theme** at the top to reset that one font. If a family
is missing, nyxr uses the theme until the family is available again.
The theme maker previews and saves the theme's own fonts. Personal choices
stay on this computer under `interface_font`, `names_font` and `code_font`.

## Layout

On a new installation, sign-in offers two previews. Choose Fluxer for the
matching dark or light theme based on your desktop. Signing in without
choosing keeps nyxr and wired.

Settings → Look lets you switch between **nyxr** (the default) and **Fluxer**.
The layout stays when you change themes. Choosing Fluxer also offers two
optional palettes, `familiar-dark` and `familiar-light`. These are nyxr themes inspired by the desktop
client. They use installed sans-serif fonts and adjust some accent colours
for contrast.

| At 100% | nyxr | Fluxer |
| --- | --- | --- |
| Server list | 60 wide, 40 pictures | 72 wide, 44 circles that round off on selection or hover |
| Channels | 232 wide, 28 per row | 320 wide, 33 per row, indented voice participants |
| Headers | 48 high, search button | 56 high, search field when space allows |
| User controls | 44 high under channels | 58 high across both lists, with call controls above |
| Messages | 40 pictures, text starts at 64 | 40 pictures, text starts at 68, taller names and reactions |
| Members | 224 wide, 28 pictures | 264 wide, 32 pictures and more space between rows |

In the Fluxer layout the first button opens direct messages. Quick switcher,
Friends and Personal notes (when available) are above the conversations.
In servers, scroll the channel list to shrink the banner. A lock marks a
channel with restricted viewing or voice access. A role icon can appear
beside the author's name.

Scroll past the last server to explore public servers or add one. Message
headers show the day and time, or just the time in compact and narrow views.

Both group messages within seven minutes. Dragged list widths carry over.
Double-click a divider to use the current layout's width again. A narrow
window gives priority to the chat. The channel switcher and call controls
remain available.
