# Tenon interface: a drafting bench

## Research before drawing

- [Autodesk Fusion workspaces](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-WORKSPACES.htm) and [Solids from sketches](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm): keep familiar task-based groups; show the distinguishing action (straight depth, rotation axis, guided path, or section change). Do not reproduce Autodesk artwork or layout.
- [Apple Human Interface Guidelines: Icons](https://developer.apple.com/design/human-interface-guidelines/icons): maintain optical weight, scale, and perspective; remove details that vanish at working sizes. Reserve conventional symbols for familiar system actions.
- [IBM Carbon: icon guidelines](https://www.carbondesignsystem.com/building-blocks/foundations/icons/guidelines): size consistently by placement. Tenon uses a 24-unit drawing grid and a 25 px ribbon size, with quieter 14–20 px supporting controls.
- [W3C/WAI: icon contrast](https://www.w3.org/WAI/WCAG21/Techniques/general/G207): test essential icon strokes against their backgrounds at 3:1 or better. Meaning must survive without hue.

[Autodesk Hole reference and artwork](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/images/icon/sld/hole.png): the image uses a cutaway, not merely a generic block plus a tiny mark. Tenon uses an orthographic cutaway with a single open cavity and a separated down arrow, without tracing the Autodesk asset. The top plane and ellipse were removed after they read as intersecting outlines at 25 px.

## Decisions for Tenon

The first redesign reads better because it has labels, but a repeated blue cube and small orange accent make too many operations look like the same thing. Several unrelated commands even reuse the same drawing: flat pattern/sheet metal, curvature continuity/check, and sketch curve offset/solid face offset.

The silhouette comes first: Extrude is an upright prism, Revolve has a visible orbit, Sweep has an elbow, and Loft widens between two profiles. Hole uses an open bore; Shell shows wall thickness around an open cavity. Fillet has a continuous arc; Chamfer has a single bevel. Sketch tools expose the geometry and their anchor points, not another miniature solid. Use a single secondary stroke per symbol for the affected edge, axis or point; hue is redundant with those shapes.

Use quiet graphite and warm paper for the interface, teal for selection and new geometry, copper for edits and amber-toned warnings, and violet only for studies. Keep one new custom mark based on a tab fitting into a slot; do not decorate every control. Keep the viewport, tree, ribbon, timeline and command panels in their familiar locations. Compact scrollable groups and Finish Sketch remain reachable before visual polish.

## Verification

Run the workspace interaction and icon tests against a local server with disposable data. Inspect the complete icon set in grayscale as well as light and dark screenshots. Check all workspaces, compact Sketch, Russian localization and the two icon sizes used in the tree and ribbon. Automated geometry/contrast checks do not replace a recognition test with new CAD users.

## Second visual pass

Review the ribbons as they actually render in the app, at normal scale and in grayscale. Where the illustration competes with the action, separate the cue from the material: the Hole arrow travels in open space, Extrude has a vertical arrow above the part, and Section hatching stays on its cut side. Shell has a broad square cavity with no down arrow. Flat Pattern, Motion, and Surface Trim/Extend get distinctive silhouettes rather than added detail. In narrow windows, present horizontal tool scroll controls only when the ribbon is actually clipped; keep Finish Sketch pinned. The Hole panel calls out the actual click target without changing drilling behavior or scope.

## Approved reference treatment

The supplied 1672 × 941 composition is the target for the dark chrome, ribbon,
left rail, history strip and Extrude controls. Files in public/reference are
small cutouts of the supplied UI glyphs only; the screenshot, robot, labels and
account UI are not bundled. The unpictured workspaces retain their existing icons
and functionality. The preview remains a live model, so selection, status,
document name and the model itself are not baked into the appearance.
