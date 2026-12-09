Open a Halo: Reach `.chud_definition` tag and its page has two tabs: **Tag Fields** and **HUD Preview**. The HUD Preview draws the HUD as the game does, using the kit's own HUD shaders (`shaders\chud\*`) and bitmaps, bent by the curvature in `ui\chud\globals`.

A Reach weapon, vehicle or biped that references a HUD gets a third tab beside Tag Fields and Model Preview: **HUD Preview**, showing that HUD the same way.

- A weapon shows its `chud interface`, and its `alt state chud interface` if it has one.
- A vehicle shows each seat's `unit hud interface`, named by the seat's marker ("Driver Seat"), and any of the unit's own HUD interfaces.
- A player biped names no HUD itself: the game globals' `player representation` pairs it with one (the Spartan's `ui\chud\spartan`, the Elite's `ui\chud\elite`, the Monitor's `ui\chud\monitor`). It opens in the skin of the same position in the HUD globals' list (Default, Dervish, Monitor), which is what colours it.

When a tag has more than one HUD, a menu at the header's left picks one.

A biped's HUD Preview has a **Weapons** card at the top of its sidebar, like the Model Preview's: **Primary** and **Backpack** pick from the kit's weapons the biped can hold (listed the first time a picker opens, as listing reads every weapon in the kit). Each picked weapon's own HUD draws over the biped's: the primary as held, the backpack weapon in the `weapon is backpacked` state, not `weapon is right hand`, so it shows as the small stowed version. In the Widgets card each weapon's collections sit under a heading of their own.

A HUD with grenades (the player HUDs, on their own pages or a biped's) draws its grenade collection once per grenade the game globals list (`globals\globals`' `grenades`: frag, then plasma), as the game does. Each copy's conditions and inputs name its grenade where the tag says `<grenade>` ("frag grenade selected", "plasma grenade count"), and its schematic, flagged `auto permute external input1`, shows that grenade's sequence of the bitmap. The Weapons card's **Grenade** menu picks which is selected (shown large, with its count) and so which are carried (small and dim); **None** selects none. Grenade counts are whole numbers, 0 to 4, starting at 2.

Halo 3 and ODST share this HUD system but lay their tags out differently. Their previews are still to come.

The page is laid out like the Bitmap and Model Preview pages: the screen in a card with a header and footer, and a sidebar of cards on the right. Drag the gap between them to widen or narrow the sidebar.

## The screen

- The **skin** menu picks which of the HUD globals' skins (Default, Dervish, Monitor and the three multiplayer ones) colours and bends the HUD.
- The **screen mode** menu, at the header's left, picks fullscreen (16:9 or 4:3) or a split-screen share of the screen. Each mode has its own virtual screen, safe area and curvature from the globals, and a widget uses the placement made for that mode, falling back to its first.
- The **View** menu:
  - **Shading**: **Game Shaders** (the default) draws each widget through the kit's own HUD shader, coloured as in game. **Bitmaps Only** draws each widget's bitmap as it is, as Foundation shows them.
  - **Shape**: **Curved** (the default) bends the HUD through the globals' curvature, as the game does; **Flat** lays it out on the virtual screen as authored, as Foundation does. It works with either shading. Widgets flagged `no curvature (and on top)` stay flat either way.
  - **Background Color**: Black (the default), the page's own colour, White or Green Screen.
  - **Play Animations** (on by default) poses each widget by its active animation at the game values in the Values card: a crosshair's pieces turned, spread and faded by its bloom. Off, the HUD is laid out unanimated, as Foundation shows it, except that widgets with no active animation still rest where booting up left them, so the boot-up's wipes and grid stay hidden.
  - **Replay Boot-Up** plays the HUD's boot-up again. It plays by itself when the preview opens and when another HUD is picked: each widget plays its `initializing` animation from the start (the line across the centre, the wipes opening out, the grid fading, the shield filling in), then stands booted. Only with Play Animations on.
  - **Guides**: **Title Safe** outlines the screen 10% in from its edges, what a TV that crops its picture may cut. **HUD Area** outlines the safe frame from the globals, where the game stretches the virtual screen. Both are off by default. With **Curved** on they are straight, as they are on a real screen, so a bent widget's distance from them is what it is in game. With **Flat** on they bow outward, by the curvature undone: they mark where the screen's real edges fall on the unbent layout, so a flat widget inside them stays inside them once bent. Foundation draws title-safe lines at 10%, 15% and 20%; only the 10% one is what the game itself uses, so it is the one kept.
- A thin border marks the screen's edge, as the bitmap preview's does, so it shows against the page's own colour.
- The footer names the screen mode, its virtual screen, and the widget under the pointer or picked.

Hover a widget to outline it with its name, and click to pick it; the outline stays on the picked widget.

## Sidebar

- **Values**: a slider, 0 to 1, for every game value this HUD's widgets read, such as **Bloom** (the weapon's barrel error), ammo loaded or shield amount (grenade counts go 0 to 4 in whole numbers). Each starts where the game would be at rest: nothing targeted, no bloom, damage, heat or charge; ammo, health, shields and energy full. Its reset button puts them all back.
- **Game State**: every state this HUD's widgets show and hide by. Tick one to put the game in that state. The screen mode's own states (`fullscreen wide` and so on) follow the screen mode menu. Its reset button goes back to holding a weapon in the right hand, unzoomed, in solo campaign, in first person with shields up, the motion tracker on and binoculars down.
- **Widgets**: every collection and widget. A widget the game state hides is dimmed; hover it to see which states it needs. Click one to pick it.

## What it reads

- A widget's placement, state, animation and render data come from the widget, or from the template tag it names, which wins.
- A widget hangs from its anchor by its origin, scaled; its animation moves it and turns it about its origin. The origin is a fraction of the sprite, -1 to 1 from edge to edge (the shield frame hangs by its top edge, -1). An origin past the edge reaches it only in proportion to the sprite's shape: the magnum's flat dashes, origins of 2, turn about a point a fraction of a pixel off their middle. That holds unless the widget's animation is flagged "do not adjust position for scale (AKA the not broken behavior)": then it nudges the sprite's centre by virtual pixels, whatever its scale. The assault rifle's crosshair dashes are authored that way, a pixel or half a pixel off centre to square up their art. A mirrored copy reflects the whole widget, turn included, about its anchor: its offset and its collection's both mirror, so the motion tracker's halves, whose offsets cancel their collection's, meet on the sensor.
- An animation's texture keyframes pick the part of the bitmap a widget shows, a scale then an offset in shares of its sprite. The compass's `yaw_slide` shows 39% of its strip's width, slid along it by the camera yaw, repeating past its end.
- The `motion sensor` anchor sits at the curvature's `sensor origin` (bottom left on fullscreen). Anchors the game moves at run time (the crosshair, navpoints) sit at the centre.
- Each bent sprite is drawn as a mesh of cells about 24 virtual pixels across, so the curvature bends its edges as well as its corners, and only its part within a quarter-screen of the virtual screen is drawn (the boot-up's grid is 188 screens wide; its far corners would land where the curvature's polynomial runs wild). Flat sprites stay one quad.
- Keyframe times are milliseconds, stored as a real in some animation tags and as a whole number in most (the boot-up's); both are read.
- A widget with no `active` animation rests where its `initializing` animation (the HUD booting up) leaves it, so the boot sequence's wipes are faded out. It stands at its last keyframes, even where they all share time 0, as the grenade schematics' boot flash does (hidden, hidden, then shown).

- Meters count their fill in ticks, the blue value each tick of their bitmap is numbered by. `chud_meter` fills ticks up to A over E. Where E is more than 1 (a meter's rounds, or 255 for the energy weapons' heat), an external input's share counts as that share of E, so heat at 70% fills 70% of the focus rifle's meter. `chud_meter_shield` fills ticks up to B (the shield before its recent damage) and flashes those past A (the shield now), so the shield amount fills its share of the ticks and its recent damage, on top, flashes.
- An animation driven by an external input (a crosshair's bloom) is posed that share of the way through it: 0 at its first keyframes, 1 at its last. A track held at one value throughout (a piece's fixed turn) doesn't count towards its length.
- A widget's size on screen is its sprite's size in texels, or a half or a third of it when its bitmap is flagged double or triple sized (as the meters and reticles are, to stay sharp as they grow). Manual texture coordinates pick out part of the bitmap, counted in those smaller units.
- Each widget draws with the shader file its render data's shader type names (`meter` is `chud_meter`).
- A meter whose maximum is in its scalar output E reads a full value as that maximum.
- Reach's meter shader numbers each tick in its bitmap's blue channel (1 to 255) and lights the ticks below scalar A ÷ E. The game feeds round counts; where E reads `zero` here (the ballistic meters), the meter's rounds are its highest tick number lying wholly inside its part of the bitmap (a tick the crop cuts through is an empty round, as the DMR's 16th), and its value (Ammo Loaded, 0 to 1) lights that share of them.
- Colour outputs read the widget's custom colours, or the skin's colour of that name in the globals (`highlight` is the skin's `highlight background`).

## Text

A text widget draws its string in the kit's own fonts, read from `maps\fonts\font_package_x3.bin` (or `font_package.bin`), which hold the glyphs at three times (or once) the virtual screen's size. Its font type is the engine's font id; the package maps ids to its fonts.

- A text widget's input string names a message in the HUD globals' `chud text` list (`ui\hud\hud_messages`). Weapon schematics are messages whose text is one private-use character: the font draws the weapon's outline for it.
- A number (`string is a number`) shows the scalar output its input string names (`chud_out_a` is output A). The preview's values run 0 to 1, so a number shows its value as a share of 100; its flags still apply (padding, decimals, `+` for kudos, `m`, `x`, brackets, minutes and seconds).
- Text is sized and placed like a bitmap: its box is the string's, from the glyphs' advances and outlines.
