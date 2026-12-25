# Input methods

Input methods such as fcitx5 write Chinese, Japanese, Korean and other text at the caret, and show their suggestions next to it.

## Set one up

```stav
program input_method {
  command = ["fcitx5"]
  protocols = [input_method, virtual_input]
}
startup = ["input_method"]
```

| Programs | What they need |
| --- | --- |
| GTK | `GTK_IM_MODULE` has to be unset |
| Qt 6.8.2 or newer | Nothing |
| Older Qt | `QT_IM_MODULE=fcitx` |
| Older Chromium and Electron | `--enable-wayland-ime --wayland-text-input-version=3` |

## Passwords

An input method learns nothing about a field that its program marks as one for passwords. Some older programs do not mark theirs, so switch the input method off there.
