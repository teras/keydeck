# KeyDeck YAML Configuration Guide

This document provides a comprehensive guide to the YAML configuration format used by the `keydeck` application. The configuration file, located at `~/.config/keydeck/config.yaml`, allows you to customize the setup for StreamDeck devices and similar hardware. On macOS and Windows it is in the `keydeck` folder of the system's own place for settings.

The window, `keydeck-config`, writes this same file. It keeps the ten earlier ones beside it (`config.<date>_<time>.yaml`), and refuses to save one that KeyDeck cannot run.

Each device is identified by its serial number or can use a generic `default` configuration.

## Table of Contents

- [Overview](#overview)
- [Configuration Structure](#configuration-structure)
- [Runtime Operations](#runtime-operations)
- [Detailed Configuration](#detailed-configuration)
  - [Global Fields](#global-fields)
  - [Services](#services)
  - [Icon Management](#icon-management)
  - [Device-Specific Configuration](#device-specific-configuration)
  - [Page Configuration](#page-configuration)
  - [Automatic Page Switching](#automatic-page-switching)
  - [Encoders](#encoders)
  - [Button Structure](#button-structure)
  - [Templates](#templates)
  - [Template Inheritance](#template-inheritance)
  - [Buttons](#buttons)
  - [Macros](#macros)
  - [Logical Operators](#logical-operators)
  - [Event System](#event-system)
- [Dynamic Parameters](#dynamic-parameters)
- [Graphics Rendering](#graphics-rendering)

## Overview

The KeyDeck configuration file defines:

- Global settings and service commands
- Individual device configurations identified by their serial numbers
- Page and button templates, macros, and named colors

## Configuration Structure

The file has five main sections:

1. **Global Fields**: Define general settings, like brightness and colors.
2. **Device Configuration**: Define settings and pages for each device, under the device's serial number, or under `default` for any other device.
3. **Page Templates**: Define reusable button layouts or actions.
4. **Buttons**: Specify reusable buttons with actions.
5. **Macros**: Define reusable action sequences with parameters.

## Runtime Operations

### Configuration Reload

KeyDeck reloads its configuration without restarting:

```bash
keydeck --daemon reload
```

On Linux this sends SIGHUP to the running server. On macOS and Windows the command is not needed: the server watches the file, and reads it again whenever it changes. Apply in the window reloads the server too.

**Behavior:**
- `~/.config/keydeck/config.yaml` is read again. If it has an error, the running configuration stays and the error goes to the log.
- Each device stays on its current page. If that page is no longer there, it goes to the main page (or the first one).
- Services start again with their new settings.
- Context variables keep their values.
- The devices are not reconnected.

**Example workflow:**
```bash
# Edit your configuration
vim ~/.config/keydeck/config.yaml

# Check it, then reload
keydeck --validate ~/.config/keydeck/config.yaml && keydeck --daemon reload

# Follow the log (on macOS and Windows it is keydeck.log, beside config.yaml)
journalctl --user -u keydeck -f
```

### Validation

```bash
keydeck --validate ~/.config/keydeck/config.yaml          # for people
keydeck --validate ~/.config/keydeck/config.yaml --json   # for programs
```

It parses the file, resolves the templates, checks the names of pages, buttons, icons, keys, events and macros, and **runs each service's command once**, for as long as its timeout, or 30 seconds. It exits with 1 when there is an error, a failed service too. With `--json` the errors are in the JSON as well, also when the file cannot be read.

A name that is not known at the top of the file is taken as a device's serial number, and in a page as a button. So a misspelled one may give no error.

### The Service

`keydeck --daemon <ACTION>` manages the server: `install` (start at login), `uninstall`, `start`, `stop`, `restart`, `status` (as JSON) and `reload`.

### Context Variables

A program can give KeyDeck a value, for pages to [switch by](#automatic-page-switching) and buttons to show with `${var:name}`:

```bash
keydeck --set mode=meeting   # an empty value (mode=) clears it
```

It does nothing when no server is running, and it is not available on Windows; the `set` action is available everywhere. The values are lost when the server stops.

### Device Information Query

`--list` shows the connected devices, each with its id, serial number and model. `--info` shows the details of one, by its id or its serial number:

```bash
keydeck --list
keydeck --info CL12345678
```

```yaml
device_id: 5548:1020
serial: CL12345678
manufacturer: VSDinside
model: MagTran M3
firmware_version: V4.VSDM3.02.005
button_layout:
  rows: 3
  columns: 5
  total: 15
button_image:
  width: 96
  height: 96
  format: JPEG
encoders: 3
is_visual: true
```

- **serial**: the key for this device in the configuration
- **button_layout**: the grid of the buttons, and how many they are
- **button_image**: the size of a button's picture in pixels
- **encoders**: number of rotary encoders (knobs); missing when there are none
- **is_visual**: whether the device has a screen

## Detailed Configuration

### Global Fields

Global fields are configurations that apply universally across devices. Available options include:

- `colors`: A dictionary of named colors: `0xRRGGBB`, `0xAARRGGBB` (blended over black), `#RRGGBB`, or the name of another color. A value that begins with `#` needs quotes. The names can be used wherever a color is asked for. In a button `0x...` needs quotes too: `background: "0x102030"`. A color that is not known is no error: the background becomes black, the text and the graphics white. Do not name a color with six characters that are all 0-9 and a-f, such as `facade`.
- `tick_time`: *(optional)* Global tick interval in seconds. Controls how often the tick event fires for all devices. Must be between 1 and 60 seconds. Default: 2 seconds.
- `brightness`: *(optional)* Global device brightness level (0-100). Default: 80.
- `background_image`: *(optional)* Full path of a picture (PNG or JPEG) that is shown behind the buttons, on the devices that support it: MagTran M3, and StreamDock M18, N1, N4, N4 Pro and XL. `~` is not understood.
- `konsole_context`: *(optional)* `true` to know which program runs in the focused Konsole window (Linux). See [Programs in a Terminal](#programs-in-a-terminal). Default: `false`.
- `konsole_apps`: *(optional)* The programs that are reported for Konsole. Default: `claude`, `codex`, `opencode`, `mc`. It does not concern kitty.
- `protected_icons`: *(optional)* List of glob patterns for icons that should be protected from cleanup. Icons matching these patterns won't be deleted even if unused. See [Icon Management](#icon-management) for details.
- `services`: *(optional)* A dictionary of background services that execute commands periodically and cache their results. Services provide data that can be referenced in button text via `${service:name}` syntax. See [Services](#services) for details.

**Note:** Button icons are stored in `~/.config/keydeck/icons`.

#### Example

```yaml
tick_time: 2
brightness: 80
colors:
  background: 0x40FFFFFF

protected_icons:
  - "icon_*"          # Protect all icons starting with "icon_"
  - "background_*"    # Protect all backgrounds
  - "state_*.png"     # Protect state-based icons

services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}'"
  weather:
    exec: "curl -s wttr.in/?format=%t"
    interval: 600
    timeout: 10
```

### Services

Services are background threads that execute commands periodically and cache their results. They enable dynamic button content that updates in real-time without blocking the main thread.

#### Service Configuration

Services are defined with the following structure:

```yaml
services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}'"
    # interval defaults to 1.0 second
  weather:
    exec: "curl -s wttr.in/?format=%t"
    interval: 600  # Update every 10 minutes
    timeout: 10    # Allow 10 seconds for network request
```

#### Service Fields

- `exec`: *(required)* Shell command to execute via bash (`cmd` on Windows)
- `interval`: *(optional)* Seconds between command executions (default: 1.0, at least 0.1)
- `timeout`: *(optional)* Maximum seconds to wait for command completion. If not specified, commands run without timeout

#### Service Behavior

- **Lazy startup**: Services start only when first referenced by a button
- **Background execution**: Each service runs in its own thread, never blocking the UI
- **Automatic retry**: If a command exits with an error or times out, the service shows "⚠" and retries on next interval
- **Cached results**: Results are cached and instantly available to all buttons

#### Referencing Services

Services are referenced in button text using `${service:name}` syntax:

```yaml
services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}'"
    # interval: 1.0 (default)

default:
  Main:
    on_tick:
      - refresh: dynamic  # Update all dynamic buttons at every tick

    button1:
      dynamic: true
      text: "CPU: ${service:cpu}%"
```

### Icon Management

KeyDeck provides icon management features to help keep your icon directory organized and prevent accidental deletion of important icons.

#### Icon Directory

Button icons are stored in `~/.config/keydeck/icons`. The configuration UI can help you manage these icons and clean up unused ones.

#### Protected Icons

The `protected_icons` field in the global configuration allows you to protect specific icons from being deleted during cleanup operations. This is useful for:

- **The picture of `background_image`**, when it is kept in the icons folder: only the icons of buttons count as in use
- **Shared icons**: Icons used across multiple configurations or templates
- **Temporary uploads**: Icons that may not be referenced yet but should be kept

#### Glob Pattern Syntax

Protected icons are specified using glob patterns, which support:

- `*` - Matches any sequence of characters
- `?` - Matches any single character
- `[abc]` - Matches any character in the brackets
- `[!abc]` - Matches any character not in the brackets

Alternatives in braces (`{png,jpg}`) are not supported: write one pattern for each.

#### Examples

**Protect icons by prefix**:
```yaml
protected_icons:
  - "icon_*"          # All icons starting with "icon_"
  - "background_*"    # All backgrounds
  - "jubler*"         # All icons starting with "jubler"
```

**Protect icons by suffix or pattern**:
```yaml
protected_icons:
  - "*_on.png"        # All "on" state icons
  - "*_off.png"       # All "off" state icons
  - "state_*.png"     # All state-based icons
```

**Protect specific extensions**:
```yaml
protected_icons:
  - "logo*.png"          # Logo files in PNG format
  - "logo*.jpg"          # and in JPG format
  - "temp_*.png"         # Temporary files
```

**Protect by use case**:
```yaml
protected_icons:
  - "cpu_*"           # CPU state icons (0-100%)
  - "battery_*"       # Battery level icons
  - "volume_*"        # Volume level icons
  - "user_*"          # User-uploaded content
```

#### Icon Cleanup Process

The window cleans up the icons from **Global**, with **Clean up...**. It shows the icons in three groups:

- **Unused**: the ones that will be deleted
- **In use**: named in a page, a template or a button definition
- **Never cleaned up**: matching a pattern in `protected_icons`

Nothing is deleted before you confirm, and deleted icons cannot be recovered.

An icon's name may have dynamic parameters in it. All the icons that such a name can match count as in use, so they need no pattern. If the whole name is a parameter (`icon: "${service:name}"`), every icon counts as in use and nothing is cleaned up.

```yaml
services:
  cpu_level:
    exec: "get-cpu-level.sh"

default:
  Main:
    button1:
      icon: "cpu_${service:cpu_level}.png"   # every cpu_*.png is in use
      actions:
        - exec: "open-task-manager"
```

#### Icon Formats

The server draws PNG and JPEG files. The window also accepts SVG, GIF, BMP and WebP, and turns them into PNG when it adds them.

### Device-Specific Configuration

Each device is defined by its serial number. If a serial number is not found, the configuration falls back to `default`. Device-specific configurations allow you to specify pages and layouts for each connected StreamDeck device.

#### Structure

- Each device has special device field parameters.
- The pages are written directly under the device, each under its name.
- Each page can include button configurations.
- Pages can be activated by the focused window or by context variables.

#### Device Fields
- **main_page**: *(optional)* Specifies the initial page to load for the device. If not defined, the first page listed will be used.
- **restore_mode**: *(optional)* What happens when no page matches the focused window any more:
  - `main`: Goes to the main page. This is the default.
  - `last`: Returns to the page from before the automatic switch.
  - `keep`: Stays on the current page.
- **press_effect**: *(optional)* How a button looks while it is pressed, on devices that report when a button goes down, for the buttons that have actions. Without it: `shrink`.
  - `type`: `shrink`, `shift` or `emboss`. Required. The last two make room for their edge while the button is not pressed too.
  - `pixels`: *(optional)* The size of the effect, at most a quarter of the button. Default: 4, or 2 for `emboss`.
  - `border_color`: *(optional)* The color of the edge.

```yaml
default:
  main_page: Main
  restore_mode: last
  press_effect:
    type: shift
    pixels: 3
  Main:
    button1:
      text: "Hello"
```

#### Page Configuration

Pages are sections within each device configuration that define sets of buttons and their behavior for different contexts, applications, or layouts. Each page represents a layout displayed on the StreamDeck and can be customized with buttons, encoders, templates, and conditions for automatic switching.

A device can have multiple pages, allowing dynamic switching based on application focus or specific user-defined actions. Each one has the following fields:

- **button1**, **button2**, ...: The buttons of the page, by their number. See [Button Structure](#button-structure).

- **encoders**: *(optional)* What the knobs of the device do. See [Encoders](#encoders).

- **inherits**: *(optional)* A list of templates this page inherits from. Templates can also inherit from other templates, enabling multi-level inheritance (e.g., page → layout → common_buttons). Buttons are merged in parent-first order, with child buttons overriding parent buttons. See [Template Inheritance](#template-inheritance) for details.

- **on_tick**: *(optional)* A list of actions to execute on each tick event (fires at the interval specified by the global `tick_time` setting, default 2 seconds). Useful for periodic updates, status checks, or time-based automations. Inherited from templates if not defined in the page. **Note:** If the page defines its own `on_tick`, it completely overrides (replaces) the inherited `on_tick` - actions are not merged. See [Available Actions for Buttons](#available-actions-for-buttons) for supported action types.

- **when**: *(optional)* Activates the page automatically. See [Automatic Page Switching](#automatic-page-switching).

- **lock**: *(optional)* A boolean value that, if `true`, prevents the page from automatically switching when focus changes. This is useful for pages that you want to remain active regardless of window focus changes (e.g., a numpad page). Note: locked pages can still be exited via manual actions like `jump` or `auto_jump`.

##### Example: Page with Tick Handler

```yaml
default:
  Main:
    on_tick:
      - refresh: dynamic
      - exec: "check-status.sh"
    button1:
      text: "${time:%H:%M}"
```

While the page is active, its `on_tick` actions run at every tick (every `tick_time` seconds). If the actions of the last tick are still waiting (`wait`, `wait_for`), the new tick does not start them again.

#### Automatic Page Switching

With `when`, a page is shown by itself. All the keys of a group must match; a list of values means any of them:

```yaml
when:
  window: [firefox, chromium]
```

| Key | Matches |
| --- | --- |
| `window` | Part of the focused window's class or title |
| `class` | Part of its class |
| `title` | Part of its title |
| any other | The whole value of the [context variable](#context-variables) with that name |

The class is the window's class on Linux, the program's name without `.exe` on Windows, and the application's name on macOS. On macOS the title is not known, so `title` never matches. On Wayland this works on KDE Plasma only. As long as no focused window is known, no page is shown by itself, by a context variable either.

Uppercase and lowercase letters are the same. Several groups are written as a list, and any one of them is enough:

```yaml
when:
  - window: kitty
    terminal_app: claude
  - class: konsole
    title: ssh
```

The first page that matches is shown. If none does, `restore_mode` decides. A page that was chosen by hand stays until another page becomes the one that matches. A page with `lock: true` is not left automatically. Values are strings, so numbers need quotes. `when` is for pages only: a template that has it is an error.

The earlier `window_name: firefox` is still read, as `when: {window: firefox}`, and the window writes it that way at the next save.

##### Programs in a Terminal

KeyDeck can know which program runs in the focused terminal. It is the context variable `terminal_app`: one of the known programs (the innermost, when one runs inside another); or `git`, when none of them runs and the folder is inside a git repository; or nothing. It keeps its value when another window gets the focus, so use it together with `window`, as above.

- **kitty** (Linux): `keydeck --integration kitty install` (also `uninstall` and `status`). It applies to the kitty windows opened from then on.
- **Konsole** (Linux): `konsole_context: true`, and `konsole_apps` for the programs to report.

#### Encoders

The knobs are under `encoders`, by their number. Each may have actions for `twist_left`, `twist_right` and `press`:

The volume keys of this example are not available on macOS.

```yaml
encoders:
  encoder1:
    twist_left:
      - key: VolumeDown
    twist_right:
      - key: VolumeUp
    press:
      - key: VolumeMute
```

#### Button Structure

Each button is defined as "button#", where `#` is the number of the button on the device, from 1. The button can either use a definition from [`buttons`](#buttons) or have its own configuration.

To use a definition, write its name as the value (`button3: num0`). Otherwise, the button configuration is defined directly with the following fields:

- **icon**: *(optional)* Specifies the path to an image file for the button. This icon will be displayed on the button. If there is no such file, it is looked up in `~/.config/keydeck/icons`. `~` is not understood. An icon that is not found is left out, and the rest of the button is drawn. Supports dynamic parameters.
- **background**: *(optional)* Background color for the button, in hexadecimal format or referencing a named color.
- **draw**: *(optional)* Array of graphics configurations for rendering dynamic visualizations (bars, gauges, multiple bars). Graphics are drawn in array order (first item first, last on top) after icon/background, before text. See [Graphics Rendering](#graphics-rendering).
- **text**: *(optional)* Text to display on the button. Supports dynamic parameters (see [Dynamic Parameters](#dynamic-parameters)), and `\n` for a new line. It is as large as fits, up to size 28. Another maximum is given with `text: {value: "Hello", font_size: 40}`. A text that does not fit is made smaller in any case, down to size 6. A text that is a number needs quotes.
- **text_color**: *(optional)* Color of the text. Default: white.
- **outline**: *(optional)* Color of a line around the letters.
- **dynamic**: *(optional)* Boolean flag to override automatic dynamic detection. When `true`, the button is always included in `refresh: dynamic`. When `false`, it is left out of it even if it contains dynamic parameters; `refresh` with its number still draws it. When omitted (recommended), automatic detection is used based on the presence of `${provider:arg}` patterns in the button's properties. See [Automatic Dynamic Detection](#automatic-dynamic-detection) for details.
- **actions**: *(optional)* List of actions to execute when the button is pressed and let go. Actions execute in sequence.

**Rendering Order**: When multiple visual elements are specified, they are layered in this order:
1. Background color (if specified)
2. Icon image (if specified)
3. Graphics (if `draw` is specified)
4. Text (if specified)

##### Available Actions for Buttons

Buttons support multiple actions, executed in sequence. An action that fails outside a `try` ends the list, and the error goes to the log.

- **Exec**: Executes a command of the shell (bash on Linux, `sh` on macOS, `cmd` on Windows). Useful for launching applications or running scripts.
  - By default the command is only started, and the next action follows at once. The action succeeds even if the program does not exist or fails, as it is the shell that was started.
  - Set `wait: true` to wait for the command to complete and check its exit status. When `wait: true`, the action fails if the command exits with non-zero status, making it compatible with `try`/`else` error handling.
  - **Example (async)**: `- exec: "firefox"`
  - **Example (sync with wait)**:
    ```yaml
    - exec: "test -f /tmp/myfile"
      wait: true
    ```
  - Set `into: name` to keep the command's output in the context variable `name`. It waits for the command, as `wait: true` does. Empty output clears the variable.
  - **Example (output)**:
    ```yaml
    - exec: "hostname"
      into: host
    ```
  - KeyDeck stands still for all its devices while it waits for a command, so use `wait` and `into` for quick ones.
- **Set**: Sets a [context variable](#context-variables). An empty value clears it. What follows in the same list has the new value at once, a `refresh` too. The pages with `when` conditions are evaluated again once the list ends or reaches a `wait`. The same holds for `into`.
  - **Example**: `- set: mode=meeting`
- **Jump**: Navigates to a specified page. Fails if there is no such page.
  - **Example**: `- jump: "Welcome"`
- **AutoJump**: Re-evaluates the current window focus and switches to the appropriate page for that application. This action bypasses page locks, making it useful as an "escape" button from locked pages.
  - **Use case**: On a locked page (like a numpad), add an auto_jump button to return to the context-appropriate page based on the currently focused window.
  - **Behavior**: Retrieves the current window class and title, then triggers the focus change logic with `force_change=true`, bypassing any lock on the current page. If no page matches, `restore_mode` decides; with `keep` the page stays.
  - **Example**: `- auto_jump:` (empty value)
  - **Example usage**:
    ```yaml
    default:
      Numpad:
        lock: true  # Page won't auto-switch on focus changes
        button17:
          icon: back.png
          actions:
            - auto_jump:  # Manual "return to context" button
    ```
- **Focus**: Brings a specified application window to focus by its window class or title. Returns an error if the focus operation fails, which can be caught with try/else.
  - **Example**: `- focus: "firefox"`
  - **Example with guaranteed focus**:
    ```yaml
    - try:
        - focus: ferdium
      else:
        - exec: "ferdium"
        - wait_for: focus
          timeout: 5.0
        - focus: ferdium
    ```
- **Key**: Sends a keyboard shortcut or keypress.
  - **Format**: `"Ctrl+Shift+T"` for combinations or `"F12"` for function keys.
  - **Example**: `- key: "LCtrl+LShift+z"`
  - A single letter, digit or sign of a US keyboard is itself. Uppercase and lowercase are the same: a capital is `Shift+a`. The plus sign is `Shift+=`. A digit alone needs quotes: `key: "5"`.
  - **Modifiers**: `Ctrl` (`LCtrl`, `Control`), `RCtrl`, `Alt` (`LAlt`), `RAlt`, `AltGr`, `Shift` (`LShift`), `RShift`, `Super` (`LSuper`), `RSuper`
  - **Keys**: `F1` to `F12`, `Esc` (`Escape`), `Enter`, `Tab`, `Space`, `Backspace`, `Insert`, `Delete`, `Home`, `End`, `PageUp`, `PageDown`, `ArrowUp`, `ArrowDown`, `ArrowLeft`, `ArrowRight`, `CapsLock`
  - **Not on macOS**: `VolumeUp`, `VolumeDown`, `VolumeMute`, `MediaPlayPause` (`PlayPause`), `MediaStop`, `MediaNext` (`NextTrack`), `MediaPrev` (`PrevTrack`), `BrowserBack`, `BrowserForward`, `BrowserRefresh`, `BrowserHome`, `BrowserSearch`, `BrowserFavorites`, `LaunchMail`, `LaunchCalculator`, `LaunchExplorer`, `Sleep` (`Standby`)
  - **Linux only**: `NumLock`, `ScrollLock`, `PrintScreen`, `Pause`, `Menu`, `MicMute`, `BrightnessUp`, `BrightnessDown`, `Eject`
  - **Windows and macOS only**: `Return`, `Up`, `Down`, `Left`, `Right`, `Win`, `Cmd`, `Meta`
  - On Wayland the desktop asks for permission the first time that keys are sent. The actions go on after the answer.
- **Text**: Types a text, whatever the keyboard's layout. Capitals, signs and letters of other languages are typed as they are.
  - **Escape sequences**: `\n` (Enter), `\t` (Tab), `\r` (Enter), `\\` (backslash), `\e` (Escape). They are read after YAML's own, so in double quotes a backslash before n, t, r or e is written with four: `"C:\\\\new"`.
  - **Example**: `- text: "Hello World!"`
  - **Example**: `- text: "Line 1\nLine 2"` (types two lines with Enter in between)
- **WaitFor**: Waits for a specific event type to occur before continuing. If the event doesn't occur within the timeout, returns an error (can be caught with try/else).

  This action pauses execution until the specified event type occurs in the system. The action queue is suspended and resumed automatically when any event of that type arrives.

  **Syntax:**
  - Simple form: `wait_for: focus` (waits at most 1 second)
  - With `timeout: 2.0` beside it, it waits at most that long

  **Supported Event Types:**
  - **focus**: Waits for any window focus change
  - **tick**: Waits for timer tick (fires at the global `tick_time` interval, default 2 seconds)
  - **sleep**: Waits for the system to go to sleep. What still waits then is lost
  - **newdevice**: Waits for a new device to connect
  - **removeddevice**: Waits for a device to disconnect
  - **page**: Waits for this device to show another page
  - **timer**: Waits for a `wait` on this device to end, of another press or of `on_tick`

  **Examples:**

  Simple wait for focus change (1 second timeout):
  ```yaml
  - wait_for: focus
  ```

  Wait for focus change with custom timeout:
  ```yaml
  - wait_for: focus
    timeout: 2.0
  ```

  **Guaranteed focus pattern**:
  ```yaml
  - try:
      - focus: ferdium
    else:
      - exec: "ferdium"
      - wait_for: focus
        timeout: 5.0
      - focus: ferdium
  ```

  **Behavior:**
  - Pauses action queue until the specified event type occurs
  - Resumes automatically when event arrives
  - Returns error on timeout (can be caught with try/else)
- **Wait**: Schedules a non-blocking pause for a specified duration (in seconds). The device remains responsive and other buttons can be pressed during the wait.
  - **Example**: `- wait: 0.5` (waits half a second, non-blocking)
- **Macro**: Calls a reusable macro with optional parameters. Parameters are substituted using `${param}` syntax.
  - **Example (simple)**: `- macro: my_macro_name`
  - **Example (with params)**:
    ```yaml
    - macro: focus_app
      app: firefox
      key: F5
    ```
- **Try**: Executes actions in sequence. If one fails, the rest of them are not executed and the ones of `else` are. Without `else` the failure is ignored. The list then goes on, unless an action of `else` fails too.
  - **Example**:
    ```yaml
    - try:
        - focus: firefox
      else:
        - exec: "firefox"
    ```
- **Return**: Ends the macro it is in, or the button's whole list, successfully, from inside any `try`, `else`, `and`, `or` too. Remaining actions are not executed, but no error is raised.
  - **Example**: `- return:`
- **Fail**: Stops execution of the current action sequence with an error. This triggers error handling in try/else blocks.
  - **Example**: `- fail:`
- **And**: Executes multiple actions sequentially. Returns success only if ALL actions succeed. Short-circuits on first failure.
  - **Example**:
    ```yaml
    - and:
        - focus: firefox
        - focus: thunderbird
    ```
- **Or**: Executes actions sequentially until one succeeds. Returns success on FIRST successful action. Returns failure if all actions fail.
  - **Example**:
    ```yaml
    - or:
        - focus: firefox
        - focus: chrome
        - focus: edge
    ```
- **Not**: Inverts the success/failure of a single action. Returns success if the action fails, failure if it succeeds.
  - **Example**:
    ```yaml
    - not:
        focus: unwanted_app
    ```
- **Refresh**: Draws buttons again. Useful for buttons that display changing information (time, system stats, etc.).
  - **Dynamic buttons**: `- refresh: dynamic` (all the [dynamic](#automatic-dynamic-detection) buttons of the current page)
  - **Single button**: `- refresh: 5` (refreshes button 5)
  - **Multiple buttons**: `- refresh: [1, 3, 7]` (refreshes buttons 1, 3, and 7)
  - A value is required: `- refresh:` alone is an error in the configuration
  - Fails if the device has no button with that number
  - **Example (auto-update)**:
    ```yaml
    default:
      Dashboard:
        on_tick:
          - refresh: dynamic  # At every tick
        button1:
          text: "${time:%H:%M:%S}"
    ```
  - **Example (manual refresh)**:
    ```yaml
    button10:
      actions:
        - exec: "update-data.sh"
          wait: true
        - refresh: [1, 2, 3]  # Refresh specific buttons after update
    ```

### Logical Operators

The `and`, `or`, and `not` actions provide boolean logic for creating complex conditions. They return success (`Ok`) or failure (`Err`) and are typically used within `try/else` blocks.

#### How They Work

- **`and:`** - ALL actions must succeed (short-circuits on first failure)
- **`or:`** - At least ONE action must succeed (short-circuits on first success)
- **`not:`** - Inverts the result of a single action (success↔failure)

All three can be nested and composed to create arbitrarily complex logic.

#### Sequential AND (Default Behavior)

Actions in a sequence implicitly use AND logic:

```yaml
actions:
  - focus: firefox    # Must succeed
  - key: F5           # Must succeed
  - text: "Done"      # Must succeed
# All three must succeed for sequence to complete
```

The explicit `and:` action is only needed when nesting conditions inside `or:` or `not:`.

#### Example 1: Browser Fallback (OR)

Try multiple browsers until one is found:

```yaml
buttons:
  button1:
    actions:
      - try:
          - or:
              - focus: firefox
              - focus: chrome
              - focus: edge
          - key: "Ctrl+T"  # Open new tab in whichever succeeded
        else:
          - text: "No browser running!"
```

#### Example 2: Guard Condition (NOT)

Ensure an app is NOT running before launching:

```yaml
buttons:
  button1:
    actions:
      - try:
          - not:
              focus: my_app
          - exec: "my_app"  # Launch only if not already running
        else:
          - focus: my_app   # Already running, just focus it
```

#### Example 2.5: Using exec with wait for Conditional Logic

Check if a file exists before processing:

```yaml
buttons:
  button1:
    actions:
      - try:
          - exec: "test -f /tmp/data.json"
            wait: true  # Wait for command to complete and check exit code
          - exec: "process-data.sh /tmp/data.json"
            wait: true
          - text: "Data processed!"
        else:
          - text: "No data file found"
```

Run a script and handle errors:

```yaml
buttons:
  button2:
    actions:
      - try:
          - exec: "my-backup-script.sh"
            wait: true  # Will fail if script returns non-zero exit code
          - text: "Backup complete!"
        else:
          - text: "Backup failed! Check logs"
```

#### Example 3: Complex Nested Logic

Express "(Firefox AND Thunderbird) OR Chrome":

```yaml
buttons:
  button1:
    actions:
      - try:
          - or:
              - and:
                  - focus: firefox
                  - focus: thunderbird
              - focus: chrome
          - text: "Condition met!"
        else:
          - text: "Condition failed"
```

#### Example 4: NOT with Composition

Check that NOT (both Firefox AND Chrome are running):

```yaml
buttons:
  button1:
    actions:
      - try:
          - not:
              and:
                - focus: firefox
                - focus: chrome
          - text: "At least one browser NOT running"
        else:
          - text: "Both browsers are running"
```

#### Example 5: Multi-Level OR Fallback

Try multiple strategies in order:

```yaml
macros:
  ensure_browser:
    actions:
      - or:
          - focus: firefox           # Try focusing existing
          - and:                     # Try launching
              - exec: "command -v firefox"  # Fails when it is not installed
                wait: true
              - exec: "firefox"
              - wait_for: focus
                timeout: 5.0
          - text: "Install Firefox"  # Give up, show message

buttons:
  button1:
    actions:
      - macro: ensure_browser
      - key: "Ctrl+T"
```

#### Important Notes

- **Side Effects**: Actions execute and may have side effects even if the overall condition fails. This is expected behavior (same as other programming languages).
- **Short-Circuit Evaluation**:
  - `and:` stops on first failure (remaining actions don't execute)
  - `or:` stops on first success (remaining actions don't execute)
- **Error Messages**: Failed conditions return descriptive error messages that can be caught with `try/else`.
- **Nesting**: Logical operators can be nested arbitrarily deep to express complex conditions.

### Event System

The following events are dispatched by the system and can be waited for using `wait_for`:

| Event Type | Dispatched When | Dispatched From |
|------------|----------------|-----------------|
| `focus` | Window focus changes (class or title) | Central event loop (`src/server.rs`) |
| `tick` | Timer fires (at global `tick_time` interval, default 2s) | Central event loop (`src/server.rs`) |
| `sleep` | System goes to sleep | Central event loop (`src/server.rs`) |
| `newdevice` | New device connected | Central event loop (`src/server.rs`) |
| `removeddevice` | Device disconnected | Central event loop (`src/server.rs`) |
| `page` | This device shows another page | Central event loop (`src/server.rs`) |
| `timer` | A `wait` on this device ends | Central event loop (`src/server.rs`) |

**Event Behavior:**
- All events are dispatched through the central event loop (`src/server.rs`)
- If a device has a pending `wait_for` with matching event type, actions resume
- `wait_for` matches only on event type, not on specific details
- Timeout: if event doesn't occur within timeout period, returns error (catchable with try/else)
- Pressing a button that has actions, or using an encoder or the touch strip, cancels the actions of that device that are still waiting. The ones of `on_tick` are not cancelled.

#### Example

```yaml
colors:
  dark: "0x202020"

buttons:
  back:
    icon: back.png
    actions:
      - auto_jump:

templates:
  home_layout:
    button1:
      icon: kitty.png
      actions:
        - focus: kitty

CL12345678:
  main_page: Welcome
  Welcome:
    button1:
      icon: kitty.png
      background: dark
      actions:
        - focus: kitty
        - jump: Kitty
    button3: back   # a button from "buttons"
  Kitty:
    when:
      window: kitty
    button3: back

8B840A19374D:
  restore_mode: last
  Main:
    inherits:
      - home_layout
  Firefox:
    when:
      window: firefox
    button4:
      icon: firefox.png
      background: dark
```


### Templates

Templates are reusable layouts applied to pages. Templates include button configurations that can be applied in the `inherits` field of a page.

#### Template Structure

The structure resembles a page configuration, with each template containing buttons and their actions.

- `button#`: Each button configuration, similar to page buttons.
- `encoders`: *(optional)* Encoder configurations, inherited one by one as the buttons are.
- `inherits`: *(optional)* Templates can inherit from other templates, enabling multi-level inheritance.
- `on_tick`: *(optional)* Tick actions that will be inherited by pages using this template.
- `lock`: *(optional)* Boolean value that will be inherited by pages using this template. If true, pages inheriting this template will be locked (preventing automatic page switching on focus changes) unless the page explicitly overrides this value.

#### Example

```yaml
templates:
  home_layout:
    button1:
      icon: kitty2.png
      actions:
        - focus: kitty
        - jump: Kitty
    button2:
      icon: thunderbird.png
      actions:
        - focus: thunderbird
        - jump: Thunderbird
```

### Template Inheritance

Template inheritance allows templates to inherit from other templates, and pages to inherit from templates. This enables powerful composition patterns where common elements (like status displays) can be shared across all pages.

#### How Inheritance Works

1. **Multi-level inheritance**: Templates can inherit from other templates, forming inheritance chains (e.g., `page → layout → common_buttons`)
2. **Parent-first merge order**: Buttons are merged starting from the most distant ancestor down to the child
3. **Child overrides parent**: Buttons defined in a child override identically-named buttons from parents
4. **on_tick override**: The `on_tick` field is **not merged** - a child's `on_tick` completely replaces the parent's
5. **lock override**: The `lock` field is **not merged** - a child's `lock` completely replaces the parent's. If not specified in the child, the parent's value is inherited

#### Inheritance Chain Example

```yaml
services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}'"
  memory:
    exec: "free | awk 'NR==2{printf \"%.0f\", $3*100/$2}'"

templates:
  # Base template - common right-side monitoring buttons
  common_right_buttons:
    on_tick:
      - refresh: dynamic  # Auto-update dynamic buttons
    button6:
      dynamic: true
      text: "${time:%d/%m}\n${time:%H:%M}"
      background: "0x1a1a1a"
      text_color: "0x00ff00"
    button12:
      dynamic: true
      text: "CPU\n${service:cpu}%"
      background: "0x1a1a1a"
    button18:
      dynamic: true
      text: "RAM\n${service:memory}%"
      background: "0x1a1a1a"

  # Navigation layout inherits common buttons
  home_layout:
    inherits:
      - common_right_buttons  # Gets buttons 6, 12, 18 and on_tick
    button1:
      icon: kitty.png
      actions: [focus: kitty, jump: Kitty]
    button2:
      icon: firefox.png
      actions: [focus: firefox, jump: Firefox]

default:
  Main:
    inherits:
      - home_layout  # Gets all of home_layout + common_right_buttons
    # Automatically has buttons 1, 2, 6, 12, 18 and on_tick

  Kitty:
    inherits:
      - home_layout
    when:
      window: kitty

  Firefox:
    inherits:
      - home_layout  # Gets all of home_layout + common_right_buttons
    button2:  # Override button2 from home_layout
      icon: firefox_custom.png
      background: "0xFF0000"
    when:
      window: firefox
```

**Result**: The `Main` page gets buttons 1, 2, 6, 12, 18 and on_tick. The `Firefox` page gets buttons 1, 6, 12, 18, on_tick, and its custom button2.

#### Multiple Inheritance

Pages and templates can inherit from multiple parents:

```yaml
templates:
  common_right_buttons:
    button12: { text: "CPU" }
    button18: { text: "RAM" }

  common_navigation:
    button1: { icon: home.png }
    button2: { icon: back.png }

default:
  Main:
    inherits:
      - common_navigation  # Applied first
      - common_right_buttons  # Applied second (can override)
    # Gets all buttons from both templates
```

Parents are applied in order - later parents override earlier ones if there are conflicts.

#### Lock Inheritance Example

The `lock` field can be inherited from templates, useful for creating categories of "locked" pages:

```yaml
templates:
  # Base template for utility pages that should stay locked
  utility_page_base:
    lock: true
    button1:
      icon: back.png
      actions:
        - auto_jump:  # Manual "return to context" button

default:
  # Numpad inherits lock: true from template
  Numpad:
    inherits:
      - utility_page_base
    # Gets lock: true automatically, plus back button
    button2: { text: "1", actions: [text: "1"] }
    button3: { text: "2", actions: [text: "2"] }
    # ... more numpad buttons

  # Calculator also inherits lock: true
  Calculator:
    inherits:
      - utility_page_base
    # Gets lock: true automatically, plus back button
    button2: { text: "+", actions: [text: "+"] }
    button3: { text: "-", actions: [text: "-"] }
    # ... more calculator buttons

  # Normal page that overrides the lock
  SpecialPage:
    inherits:
      - utility_page_base
    lock: false  # Override: this page can auto-switch
    # Gets back button but NOT locked
```

**Result**: Both `Numpad` and `Calculator` pages are locked (won't auto-switch on focus changes), while `SpecialPage` explicitly overrides to unlock itself.

#### Cycle Detection

The system detects circular inheritance and reports an error, when a page inherits one of the templates:

```yaml
templates:
  template_a:
    inherits: [template_b]
  template_b:
    inherits: [template_a]

default:
  Main:
    inherits: [template_a]  # Error: Circular inheritance!
```

**Error message**: `Error resolving templates for page 'Main': Circular template inheritance detected: template_a → template_b → template_a`

#### Override Behavior

- **Buttons**: Child buttons completely replace parent buttons with the same name
- **on_tick**: Child's `on_tick` completely replaces parent's `on_tick` (not merged)
- **lock**: Child's `lock` completely replaces parent's `lock` (not merged). If child doesn't specify lock, parent's value is inherited
- **Encoders**: A child's encoder completely replaces the parent's encoder with the same number
- **when**: Page-specific, not allowed in templates

#### Best Practices

1. **Create a common base template** for elements that appear on all pages (date, CPU, RAM, etc.)
2. **Use inheritance chains** for logical groupings (base → layout → page)
3. **Keep templates focused** - each template should have a single responsibility
4. **Document inheritance chains** in comments to help future maintenance

### Buttons

The `buttons` section defines individual button configurations, which can be reused across device pages. Each button is defined by a unique name.

#### Example

```
buttons:
  num0:
    icon: 0.png
    actions:
    - key: "0"

default:
  Main:
    button3: num0
```

### Macros

The `macros` section defines reusable action sequences with optional parameters. Macros help reduce configuration repetition and enable complex, parameterized behaviors.

#### Macro Structure

Each macro has:
- **params** *(optional)*: A map of parameter names to default values
- **actions** *(required)*: A list of actions to execute when the macro is called

Parameters can be referenced in actions using the `${parameter_name}` syntax.

#### Basic Syntax

```yaml
macros:
  macro_name:
    params:  # Optional default parameter values
      param1: default_value1
      param2: default_value2
    actions:
      - focus: ${param1}
      - wait: 0.1
      - key: ${param2}
```

#### Calling Macros

Macros are called using the `macro` action:

```yaml
# Simple call (no parameters, uses defaults)
- macro: macro_name

# Call with parameters
- macro: macro_name
  param1: custom_value1
  param2: custom_value2
```

#### Parameter Substitution

Parameters are substituted anywhere `${param}` appears in action strings:

```yaml
macros:
  send_greeting:
    params:
      name: World
    actions:
      - text: "Hello ${name}!"
      - exec: "echo 'Greeted ${name}' >> /tmp/log"

buttons:
  button1:
    actions:
      - macro: send_greeting
        name: Alice  # Types "Hello Alice!"
```

#### Example 1: Simple Macro (No Parameters)

```yaml
macros:
  home_button:
    actions:
      - auto_jump:

buttons:
  button15:
    icon: home.png
    actions:
      - macro: home_button
```

#### Example 2: Macro with Parameters and Defaults

```yaml
macros:
  focus_and_refresh:
    params:
      app: firefox
      key: F5
    actions:
      - focus: ${app}
      - wait: 0.1
      - key: ${key}

buttons:
  button1:
    actions:
      - macro: focus_and_refresh
        app: chrome
        key: "Ctrl+r"
```

#### Example 3: Nested Macros

Macros can call other macros:

```yaml
macros:
  safe_focus:
    params:
      app: firefox
    actions:
      - try:
          - focus: ${app}
        else:
          - fail:    # Stops the macro that called this one too
      - wait: 0.1

  focus_and_act:
    params:
      app: firefox
      action_key: F5
    actions:
      - macro: safe_focus
        app: ${app}
      - key: ${action_key}

buttons:
  button1:
    actions:
      - macro: focus_and_act
        app: thunderbird
        action_key: "Ctrl+Shift+A"
```

#### Example 4: Macro with WaitFor

Macros can include `wait_for` actions and will pause correctly:

```yaml
macros:
  guaranteed_focus:
    params:
      app: firefox
    actions:
      - try:
          - focus: ${app}
        else:
          - exec: "${app}"  # Launch if not running
          - wait_for: focus
            timeout: 5.0
          - focus: ${app}

buttons:
  button1:
    actions:
      - macro: guaranteed_focus
        app: ferdium
      - key: "Ctrl+1"  # Executes after focus succeeds
```

#### Example 5: Macro in Try/Else with Error Handling

```yaml
macros:
  critical_operation:
    params:
      target: myapp
    actions:
      - focus: ${target}
      - wait: 0.2
      - key: "Ctrl+S"

buttons:
  button1:
    actions:
      - try:
          - macro: critical_operation
            target: vscode
        else:
          - text: "Operation failed!"
```

#### Example 6: Using Return and Fail

The `return` and `fail` actions provide flow control within macros:

```yaml
macros:
  validate_and_act:
    params:
      app: firefox
    actions:
      - try:
          - focus: ${app}
        else:
          - return:  # Stop successfully if app not found
      - key: F5  # Only runs if focus succeeded

  strict_validate:
    params:
      app: firefox
    actions:
      - try:
          - focus: ${app}
        else:
          - fail:  # Propagate error upward
      - key: F5

buttons:
  button1:
    actions:
      - macro: validate_and_act
        app: firefox
      - text: "Done"  # Always executes

  button2:
    actions:
      - try:
          - macro: strict_validate
            app: nonexistent
        else:
          - text: "Failed!"  # Executes if macro fails
```

#### Example 7: Real-World Pattern - Multi-Window Workflow

```yaml
macros:
  switch_ferdium_channel:
    params:
      channel: "1"
      message: ""
    actions:
      - try:
          - focus: ferdium
        else:
          - return:
      - wait: 0.1
      - key: "Ctrl+${channel}"
      - wait: 0.1
      - text: "${message}"

buttons:
  button1:
    icon: slack.png
    actions:
      - macro: switch_ferdium_channel
        channel: "1"
        message: "Hello team!"

  button2:
    icon: discord.png
    actions:
      - macro: switch_ferdium_channel
        channel: "2"
        message: "Status update"
```

#### Important Notes

- **Parameter Scope**: Each macro call has isolated parameter scope. Nested macros receive their own parameter values.
- **Recursive Macros**: A macro may call itself as its last action, after a `wait`, and so repeat until another button is pressed. One that calls itself without a pause ends with an error.
- **Values are strings**: Numbers need quotes in the call (`channel: "1"`). A parameter cannot take the place of a number: `wait: ${delay}`, `timeout: ${delay}` and `refresh: ${button}` fail when the macro is called.
- **Error Handling**: If a macro is not found or parameter substitution fails, an error is raised that can be caught with try/else.
- **Late Binding**: Macros are expanded at button press time, not configuration load time.

## Dynamic Parameters

Dynamic parameters show real-time information in a button's `text`, in its `icon` and in the `value` of its graphics. They use the `${provider:argument}` syntax and are evaluated whenever the button is drawn. They are not evaluated in actions.

A button is drawn again only by `refresh`, or when its page is shown: a new value of a service or of a variable does not draw it by itself. So a page with such buttons needs `- refresh: dynamic` in its `on_tick`.

### Available Providers

#### 1. Time Provider (`${time:FORMAT}`)

Displays current date/time using strftime format strings.

**Examples:**
- `${time:%H:%M:%S}` → "14:32:45" (hours:minutes:seconds)
- `${time:%Y-%m-%d}` → "2025-10-20" (date)
- `${time:%A, %B %d}` → "Monday, October 20"
- `${time:%I:%M %p}` → "02:32 PM" (12-hour format)

Common format codes:
- `%H` - Hour (24-hour, 00-23)
- `%I` - Hour (12-hour, 01-12)
- `%M` - Minute (00-59)
- `%S` - Second (00-59)
- `%p` - AM/PM
- `%Y` - Year (4 digits)
- `%m` - Month (01-12)
- `%d` - Day (01-31)
- `%A` - Weekday name
- `%B` - Month name

#### 2. Environment Variable Provider (`${env:VAR}`)

Reads environment variables from the process.

**Examples:**
- `${env:USER}` → Current username
- `${env:HOME}` → Home directory path
- `${env:PATH}` → System PATH variable

**Error Handling:** If variable doesn't exist, displays "⚠"

#### 3. Service Provider (`${service:NAME}`)

References a background service's cached output. Services must be defined in the global `services` section.

**Example:**
```yaml
services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}'"
  memory:
    exec: "free -m | awk 'NR==2{printf \"%.0f%%\", $3*100/$2}'"

default:
  Main:
    on_tick:
      - refresh: dynamic  # Update dynamic buttons at every tick

    button1:
      dynamic: true
      text: "CPU: ${service:cpu}%"

    button2:
      dynamic: true
      text: "RAM: ${service:memory}"
```

**Error States:**
- "..." - Service starting (first update in progress)
- "⚠" - Service failed or not defined

#### 4. System Provider (`${system:METRIC}`)

Displays built-in system metrics without requiring background services. KeyDeck samples CPU, memory, and temperature sensors directly from the host and caches the results for sub-second reuse.

**Available metrics:**

| Metric | Description |
| --- | --- |
| `cpumax` | Highest usage among all CPU cores (percentage) |
| `cpuavg` | Average CPU usage across all cores (percentage) |
| `ram` | RAM usage percentage (used vs total) |
| `tempcpu` | CPU temperature in °C |
| `tempgpu` | GPU temperature in °C (if sensors exposed) |
| `tempnvme` | NVMe controller temperature in °C (if sensors exposed) |

Temperatures have one decimal. Any value starting with `temp` and a name attempts to match an available sensor label. For example, `${system:tempchipset}` will search for a sensor whose label contains "chipset". When a sensor does not exist or the system restricts access, the provider returns "⚠".

**Examples:**

```yaml
button1:
  dynamic: true
  text: "CPU ${system:cpumax}%"

button2:
  dynamic: true
  text: "RAM ${system:ram}%"

button3:
  dynamic: true
  text: "CPU ${system:tempcpu}°C"
```

#### 5. Context Variable Provider (`${var:NAME}`)

Shows a [context variable](#context-variables), set by `keydeck --set`, by the `set` action or by `exec` with `into`. It is empty when the variable is not set.

```yaml
button1:
  text: "${var:mode}"
```

### Combining Multiple Providers

Multiple parameters can be combined in a single text string:

```yaml
button1:
  dynamic: true
  text: "${time:%H:%M} | ${env:USER} | CPU: ${service:cpu}%"
```

### Complete Example: System Monitor Dashboard

```yaml
services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}'"
  memory:
    exec: "free -m | awk 'NR==2{printf \"%.0f%%\", $3*100/$2}'"
  disk:
    exec: "df -h / | tail -1 | awk '{print $5}'"
  uptime:
    exec: "uptime -p | sed 's/up //'"
    interval: 60

default:
  Dashboard:
    on_tick:
      - refresh: dynamic  # Auto-update all dynamic buttons

    button1:
      dynamic: true
      text: "${time:%H:%M:%S}"
      background: "0x000000"

    button2:
      dynamic: true
      text: "CPU\n${service:cpu}%"
      background: "0x1a1a1a"

    button3:
      dynamic: true
      text: "RAM\n${service:memory}"
      background: "0x1a1a1a"

    button4:
      dynamic: true
      text: "DISK\n${service:disk}"
      background: "0x1a1a1a"

    button5:
      dynamic: true
      text: "Uptime:\n${service:uptime}"
      background: "0x1a1a1a"

    button15:
      text: "Refresh"
      actions:
        - refresh: dynamic  # Manual refresh button
```

### Automatic Dynamic Detection

Buttons are automatically detected as dynamic based on their content, so `dynamic: true` is not needed in most cases.

#### How It Works

At configuration load time, KeyDeck scans all buttons and automatically detects dynamic parameters:

**Dynamic patterns** (with colon `:`):
- `${time:FORMAT}` - Time provider
- `${env:VAR}` - Environment variable
- `${service:NAME}` - Service provider
- `${system:METRIC}` - System provider
- `${var:NAME}` - Context variable

**Non-dynamic patterns** (no colon - these are macro parameters):
- `${param}` - Macro parameter placeholder
- `${value}` - Macro parameter placeholder

#### What Gets Scanned

The automatic detection analyzes:
1. **Button text** field (both simple and detailed variants)
2. **Button icon** field
3. **Button draw.value** field (graphics data sources)
4. **Button actions** (exec, text, key, focus commands)
5. **Macro calls** - both call-site parameters and macro body content
6. **Nested actions** (try/else, and, or, not blocks)

A pattern in an action makes the button dynamic, but it is not replaced by its value there.

#### Examples

**Automatic detection** (no `dynamic:` needed):
```yaml
button1:
  text: "CPU: ${service:cpu}%"  # Automatically dynamic ✓

button2:
  draw:
  - type: bar
    value: ${service:memory}     # Automatically dynamic ✓
    range: [0, 100]

button3:
  icon: "state_${var:mode}.png"  # Automatically dynamic ✓
```

**Manual override** (when needed):
```yaml
button4:
  text: "Static Label"
  dynamic: true   # Force dynamic even without ${...} patterns

button5:
  text: "Cached: ${service:cpu}%"
  dynamic: false  # Exclude from auto-refresh despite having ${...}
```

#### Edge Cases and Limitations

- A macro parameter with a colon in its name makes the button dynamic, as it looks like a provider. Avoid it.
- A macro with dynamic patterns, or a call that gives it one, makes the button dynamic. The pattern itself is not replaced by its value.

#### Best Practices

1. **Omit `dynamic:` field**: Let automatic detection handle it (works 95% of the time)
2. **Use `dynamic: true`** only when:
   - Button needs refresh but has no `${provider:arg}` patterns
   - You want to force refresh for buttons with computed/complex content
3. **Use `dynamic: false`** only when:
   - Button has `${provider:arg}` but should NOT auto-refresh
   - Content is intentionally static after initial evaluation
4. **Use appropriate intervals**: Set service `interval` based on update frequency needs
   - Fast updates (1s): CPU, memory, time
   - Moderate (30-60s): Disk, network stats
   - Slow (600s+): Weather, external APIs
5. **Handle errors gracefully**: Services show "⚠" on failure and automatically retry
6. **Optimize commands**: Keep service commands fast (<1s) to avoid timeouts
7. **Share services**: Multiple buttons can reference the same service efficiently


## Graphics Rendering

The `draw` configuration enables dynamic graphical visualizations on buttons, such as progress bars, gauges, and multi-bar displays. Graphics are rendered in real-time based on data from services, creating visual dashboards for system monitoring and status indicators.

**Rendering Pipeline**: Graphics are composited in this order:
1. Background color
2. Icon image
3. **Graphics** (from `draw` array - drawn in order, first item first, last item on top)
4. Text overlay (always on top)

### Basic Syntax

```yaml
button1:
  background: "#000000"    # Optional: button background
  draw:                    # Graphics layer (array of graphics)
  - type: gauge            # Required: graphic type
    value: ${service:cpu}  # Required: data source
    range: [0, 100]        # Required: [min, max] values
    color: "#00ff00"       # Optional: solid color
  text: "CPU"              # Optional: text overlay
```

**Multiple Graphics Layers**:
You can stack multiple graphics on a single button. They are drawn in array order (first item drawn first, last item painted on top):

```yaml
button1:
  draw:
  - type: bar              # Background bar (drawn first)
    value: ${service:memory}
    range: [0, 100]
    color: "#0088ff"
  - type: gauge            # Gauge overlay (drawn on top)
    value: ${service:cpu}
    range: [0, 100]
    color: "#ff6600"
  text: "System"           # Text always rendered last
```

### Graphic Types

#### 1. `gauge`
Circular arc gauge (speedometer style), sweeping from bottom-left to bottom-right.

**Use cases**: Percentage indicators, RPM, speed displays

**Example**:
```yaml
button1:
  draw:
  - type: gauge
    value: ${service:disk_usage}
    range: [0, 100]
    color: "#00ffff"
```

#### 2. `bar`
Unified progress bar supporting all 4 directions (horizontal and vertical).

**Directions**:
- `left_to_right`: Horizontal fill from left (good for: network speed, download progress)
- `right_to_left`: Horizontal fill from right
- `top_to_bottom`: Vertical fill from top
- `bottom_to_top`: Vertical fill from bottom (default - good for: CPU, memory, volume)

**Use cases**: CPU usage, memory usage, network speed, temperature, volume levels

**Example - Vertical (default)**:
```yaml
button2:
  background: "#1a1a1a"
  draw:
  - type: bar
    value: ${service:cpu_usage}
    range: [0, 100]
    color: "#ff6600"
  text: "CPU"
```

**Example - Horizontal**:
```yaml
button3:
  background: "#1a1a1a"
  draw:
  - type: bar
    value: ${service:network_speed}
    range: [0, 100]
    direction: left_to_right
    color: "#00ff00"
  text: "Network"
```

#### 3. `multi_bar`
Multiple bars with support for all 4 directions.

**Directions**:
- `bottom_to_top` (default): Vertical bars side-by-side (good for: CPU cores, multi-channel levels)
- `top_to_bottom`: Vertical bars side-by-side, filling from top
- `left_to_right`: Horizontal bars stacked vertically (good for: network interfaces, storage volumes)
- `right_to_left`: Horizontal bars stacked vertically, filling from right

**Service must return space-separated values**: `"45 67 23 89"`

**Example - Vertical bars (default)**:
```yaml
services:
  cpu_cores:    # the first four cores, over half a second
    exec: |
      (grep '^cpu[0-3] ' /proc/stat; sleep 0.5; grep '^cpu[0-3] ' /proc/stat) |
      awk '{t=0; for (i=2; i<=9; i++) t+=$i; d=$5+$6
            if ($1 in T) printf "%d ", 100*(1-(d-D[$1])/(t-T[$1])); T[$1]=t; D[$1]=d}'

default:
  Main:
    on_tick:
      - refresh: dynamic
    button3:
      draw:
      - type: multi_bar
        value: ${service:cpu_cores}
        range: [0, 100]
        color: "#ff00ff"
        bar_spacing: 2
      text: "Cores"
```

**Example - Horizontal bars**:
```yaml
button4:
  draw:
  - type: multi_bar
    value: ${service:network_interfaces}
    range: [0, 100]
    direction: left_to_right
    color: "#00ffff"
    bar_spacing: 2
```

### Configuration Parameters

#### Required Parameters

- **type**: Graphic type (`gauge`, `bar`, `multi_bar`)
- **value**: Data source, such as `${service:name}` or `${system:ram}` (or a static number in quotes, for testing)
- **range**: Array `[min, max]` defining the value range

#### Optional Parameters

- **color**: Solid color in hex format (`"#RRGGBB"` or `"0xRRGGBB"`) or a named color. Default: white
- **color_map**: Gradient color map with smooth interpolation (see [Color Gradients](#color-gradients))
- **width**: Graphic width in pixels. Default: button width minus padding
- **height**: Graphic height in pixels. Default: button height minus padding
- **position**: Array `[x, y]` for top-left position. Default: `[padding, padding]`
- **padding**: Padding around graphic in pixels. Default: 5
- **direction**: Fill direction for bars (`bottom_to_top`, `top_to_bottom`, `left_to_right`, `right_to_left`)
- **segments**: Number of discrete blocks for segmented display (VU meter style), for bars only. Default: continuous fill
- **bar_spacing**: Spacing between bars for multi_bar types in pixels. Default: 2

### Color Gradients

Use `color_map` instead of `color` for smooth color transitions based on value percentage.

**Format**: Array of `[threshold, color]` pairs where threshold is 0-100.

**Example - Traffic Light Gradient**:
```yaml
button1:
  draw:
  - type: bar
    value: ${service:cpu}
    range: [0, 100]
    color_map:
      - [0, "#00ff00"]      # Green at 0%
      - [50, "#ffff00"]     # Yellow at 50%
      - [80, "#ff6600"]     # Orange at 80%
      - [100, "#ff0000"]    # Red at 100%
    # Colors interpolate smoothly between thresholds
```

### Segments (VU Meter Style)

The `segments` parameter divides graphics into discrete LED-style blocks instead of continuous fill.

**Without segments** (continuous):
```yaml
draw:
- type: bar
  value: ${service:volume}
  range: [0, 100]
  direction: left_to_right
  # Fills smoothly: ████████░░░░░░
```

**With segments** (discrete blocks):
```yaml
draw:
- type: bar
  value: ${service:volume}
  range: [0, 100]
  direction: left_to_right
  segments: 10
  # Fills in blocks: ██ ██ ██ ░░ ░░
```

**VU Meter Example**:
```yaml
button1:
  draw:
  - type: bar
    value: ${service:audio_level}
    range: [0, 100]
    direction: bottom_to_top
    segments: 12
    color_map:
      - [0, "#00ff00"]     # Green for low
      - [70, "#ffff00"]    # Yellow for medium
      - [90, "#ff0000"]    # Red for peaks
```

### Complete Examples

#### System Monitor Dashboard

```yaml
services:
  cpu:
    exec: "LC_ALL=C top -bn1 | grep 'Cpu' | awk '{print $2}' | sed 's/%Cpu(s)://'"
  memory:
    exec: "free | awk 'NR==2{printf \"%.0f\", $3*100/$2}'"
  disk:
    exec: "df -h / | tail -1 | awk '{print $5}' | sed 's/%//'"

default:
  Dashboard:
    on_tick:
      - refresh: dynamic  # Update all dynamic buttons at every tick

    button1:
      dynamic: true
      background: "#1a1a1a"
      draw:
      - type: bar
        value: ${service:cpu}
        range: [0, 100]
        color_map:
          - [0, "#00ff00"]
          - [70, "#ffff00"]
          - [90, "#ff0000"]
      text: "CPU\n${service:cpu}%"

    button2:
      dynamic: true
      background: "#1a1a1a"
      draw:
      - type: bar
        value: ${service:memory}
        range: [0, 100]
        color: "#00ffff"
      text: "RAM\n${service:memory}%"

    button3:
      dynamic: true
      background: "#1a1a1a"
      draw:
      - type: gauge
        value: ${service:disk}
        range: [0, 100]
        color_map:
          - [0, "#00ff00"]
          - [80, "#ff9900"]
          - [95, "#ff0000"]
      text: "Disk\n${service:disk}%"
```

#### Multi-Core CPU Monitor

```yaml
services:
  cpu_cores:    # the first four cores, over half a second
    exec: |
      (grep '^cpu[0-3] ' /proc/stat; sleep 0.5; grep '^cpu[0-3] ' /proc/stat) |
      awk '{t=0; for (i=2; i<=9; i++) t+=$i; d=$5+$6
            if ($1 in T) printf "%d ", 100*(1-(d-D[$1])/(t-T[$1])); T[$1]=t; D[$1]=d}'
    interval: 1
    timeout: 3

default:
  Main:
    on_tick:
      - refresh: dynamic

    button1:
      dynamic: true
      background: "#000000"
      draw:
      - type: multi_bar
        value: ${service:cpu_cores}
        range: [0, 100]
        color_map:
          - [0, "#00ff00"]
          - [75, "#ffff00"]
          - [90, "#ff0000"]
        bar_spacing: 2
        segments: 10  # Each core shows as segmented bar
      text: "CPU Cores"
```

#### Volume (Stereo)

```yaml
services:
  audio_left:
    exec: "pactl list sinks | grep 'Volume:' | awk '{print $5}' | sed 's/%//'"
  audio_right:
    exec: "pactl list sinks | grep 'Volume:' | awk '{print $12}' | sed 's/%//'"

default:
  Audio:
    on_tick:
      - refresh: dynamic
    button1:
      dynamic: true
      draw:
      - type: bar
        value: ${service:audio_left}
        range: [0, 100]
        direction: bottom_to_top
        segments: 15
        color_map:
          - [0, "#00ff00"]
          - [80, "#ffff00"]
          - [95, "#ff0000"]
      text: "L"

    button2:
      dynamic: true
      draw:
      - type: bar
        value: ${service:audio_right}
        range: [0, 100]
        direction: bottom_to_top
        segments: 15
        color_map:
          - [0, "#00ff00"]
          - [80, "#ffff00"]
          - [95, "#ff0000"]
      text: "R"
```

### Best Practices

1. **Combine with services**: Graphics work best with background services providing real-time data
2. **Dynamic by itself**: A button whose graphics have `${...}` in their `value` needs no `dynamic: true`
3. **Use on_tick for updates**: Put `- refresh: dynamic` in the `on_tick` of your page to auto-update graphics
4. **Choose appropriate types**:
   - Gauge: Rotary-style indicators (RPM, speed, percentage)
   - Bar: Linear metrics (percentages, speeds). Use `segments` for segmented VU meter style
   - Multi-bar: Comparing multiple values (CPU cores, network interfaces)
5. **Color coding**: Use `color_map` to indicate states (green=good, yellow=warning, red=critical)
6. **Layering**: Combine graphics with text overlays for labeled displays

### Troubleshooting

**Graphics not showing**:
- Verify service is defined and running
- Check that the value is a plain number, `45.2` and not `45%` or `45,2` (show it with `text: "${service:name}"`)
- Make sure `dynamic: false` is not set
- Confirm `on_tick` includes `refresh: dynamic`

**Wrong colors**:
- Verify hex color format: `"#RRGGBB"` or `"0xRRGGBB"`
- Check color_map thresholds are in 0-100 range

**Multi-bar not displaying all bars**:
- Verify service returns space-separated values
- Check that all values are numeric
- Ensure range accommodates all values
