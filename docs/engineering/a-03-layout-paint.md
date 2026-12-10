# From a box to a pixel and back to a node

**Learning objectives:** derive constrained flex widths, distinguish advance from ink and distinguish a layout rectangle from an interactive region.

## Three representations of the same element

The DOM records parentage and content, not coordinates. Layout consumes styles and constraints to produce fragments with geometry; one element need not have precisely one painted rectangle. Wrapped inline text is the obvious counterexample. Rasterization consumes geometry and paint details to draw pixels. Hit-testing travels in a different direction: given coordinates, determine which node is eligible to receive input. Never infer that a point is interactive from a bounding rectangle alone.


~~~text
DOM + computed styles + viewport + text metrics
                    │
                    ▼
             layout fragments ─── paint → pixels
                    └──────────── point + clips → node
~~~


## Solve a flex row by hand

The regression test uses a 300 px flex row with three 50 px bases, two 10 px gaps, growth factors 1:2:1, and a 60 px maximum on the first item. Available width for boxes is 280. Subtract 150 of bases, leaving 130. An unconstrained distribution gives widths 82.5, 115 and 82.5. The first violates its maximum. Freeze it at 60, not at its original 50. The other two now share 220 total, or 120 beyond their bases; divide 120 in ratio 2:1. Final widths: **60, 130, 90**. Offsets from zero are 0, 70, 210. Check the conservation equation: 60 + 130 + 90 + 20 = 300.

A shortcut that clamps the first item after distribution leaves spare space stranded. A test of total width catches that mistake but not an exchange of the last two widths. Assert each rectangle and both offsets. Use a margin-free body so an unrelated origin shift does not obscure the calculation.

## Text has a measuring instrument

Two strings with the same number of characters can have different advances. A trailing emoji family in a fallback list must not unexpectedly widen ordinary spaces and digits. The font regression measures a space, a digit and a short punctuated number first with sans-serif, then with additional emoji families; those advances should be unchanged in that fixture. It also measures an emoji separately. This is stronger than eyeballing a screenshot and less brittle than demanding one absolute width on all operating systems. Font availability and shaping are inputs, not noise to be silently discarded.

## Bounds versus clipping

A second fixture positions a 40 × 40 box and applies an inset clip of 50% while it is neither focused nor active. Layout still reports width 40. A point inside its old bounds does not select that clipped node. Separately, a position-only background shorthand on a button resets its fill to transparent. Four distinct assertions are possible here: assigned width, paint property, clipped drawing, and selected node. The fixture directly checks the first, second and hit target; it does not compare a screenshot.

**Lab.** If a label overflows, first measure text advance with the actual font, then inspect item widths, then paint. If clicks miss only after scrolling, record the coordinate system and viewport origin before changing the layout arithmetic. A screenshot verifies appearance, not the destination of a click.

## Read the implementation

- [src/layout/mod.rs](../../src/layout/mod.rs)
- [src/layout/flex.rs](../../src/layout/flex.rs)
- [src/layout/inline.rs](../../src/layout/inline.rs)
- [src/fonts.rs](../../src/fonts.rs)
- [src/raster.rs](../../src/raster.rs)
- [tests/layout.rs](../../tests/layout.rs)

~~~sh
cargo test --test layout flex_distribution_freezes_items_at_bounds
cargo test --test layout position_only_background_resets_button_fill_and_inset_clips_hit_testing
cargo test --test layout trailing_emoji_family_does_not_capture_plain_spacing_or_digits
~~~

[日本語](../../docs-ja/engineering/a-03-layout-paint.md)
