# Renders and animations

The **Render** tab makes pictures and videos to show a design.

## Photo render

**Photo render** (Shift+R) covers the view with a picture traced path by path on the graphics card. It starts grainy and
gets cleaner with every sample. Turn or zoom the view and it starts over from there.

- **Lighting:** studio, daylight, dark or sunset. A soft key light comes from above and to the front left.
- **Size:** as the window, or 1280×720 up to 3840×2160.
- **Quality:** draft (64 samples), good (256) or best (1024).
- **Floor with shadows:** a floor under the model that catches its shadow.

Each part looks like what it is made of. The name of the component's material decides:

| Material | Looks like |
|---|---|
| steel, stainless steel, aluminium, titanium, brass, bronze, copper, gold | metal, tinted by the part's colour |
| glass, acrylic, polycarbonate | clear |
| rubber, TPU, silicone | matt |
| oak, pine, birch, walnut, plywood, MDF | wood finish (the part's colour) |
| anything else (PLA, PETG, ABS…) | plastic with a little gloss |

**Save PNG** writes the picture as it is now.

## Animations

An animation is a few key moments, eased into each other. Each moment holds:

- the camera: where it looks from, at what and how close;
- how far the parts of an assembly are taken apart, or how many steps of a kept exploded view have played;
- how far a kept motion study has run.

Ready-made ones:

- **Turntable:** the camera goes once round at an even speed.
- **Take apart:** the parts come apart while the camera swings, then come back.
- **Motion:** plays the kept motion study (Assemble → Motion Study → Keep in the document).

To make your own, move the playhead, set up the view and press **Key**. A key remembers the camera, the take-apart and
the motion at that moment. Pick a key (a diamond on the strip) to change its easing:

- **smooth:** starts and stops gently, and passes through the keys between without jerks;
- **steady:** an even speed, as a turntable needs.

**Keep** saves the animation in the document.

**MP4 video** records it at 24, 30 or 60 frames a second. There are two ways:

- **Fast** draws each frame at once, with the same materials and soft shadows.
- **Photo 32 / 128 / 512** traces every frame. That takes from seconds to minutes a frame.

The video is H.264, so it plays in QuickTime, browsers and on phones.

## For agents

The `animation` tool keeps animations in the document. A window that opens the document can then play and record them:

```json
{"tool": "animation", "args": {"name": "Show", "preset": "explode", "seconds": 8}}
{"tool": "animation", "args": {"name": "Fly", "seconds": 5, "keys": [
  {"t": 0, "view": "iso", "explode": 0},
  {"t": 2.5, "view": "front", "size": 120, "explode": 1.2},
  {"t": 5, "view": "iso2", "explode": 0}]}}
```

- **Views:** iso, iso2, iso3, iso4, front, back, left, right, top, bottom, or [x, y, z] towards the viewer. You can also
  give `yaw` and `pitch` in degrees.
- **Turns:** between two named views the camera takes the shorter way round. A `yaw` given outright is used as it is,
  so a turntable can go past 360°.
- **Defaults:** a key without `size` fits the model. Taking apart and motion start from rest unless a key says otherwise.

`media_save` writes a picture or video given in base64 to a file. The window saves its renders and recordings with it.
