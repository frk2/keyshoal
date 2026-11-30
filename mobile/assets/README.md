# Launcher icon

The launcher artwork uses the [GTK desktop icon](../../crates/keyshoal-gtk/data/icons/hicolor/scalable/apps/app.keyshoal.Vault.svg)
as its source. It keeps the blue gradient, waves, and white keyhole, and
extends the artwork to the edges so each launcher applies its own mask.

- `icon.png` is the opaque 1024 × 1024 image used by iOS and Android's legacy launcher.
- `adaptive-icon-background.png` and `adaptive-icon-foreground.png` are the
  1024 × 1024 Android adaptive layers. The background carries the blue
  gradient and waves. The foreground keeps the keyhole inside the center
  safe area, with transparent space around it for launcher masks and motion.

Expo prebuild generates the native icon resources from these files. Changing
them requires a new native build.
