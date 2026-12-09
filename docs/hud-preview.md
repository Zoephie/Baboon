Open a Halo: Reach `.chud_definition` tag and its page has two tabs: **Tag Fields** and **HUD Preview**. The HUD Preview draws the HUD as the game does, using the kit's own HUD shaders (`shaders\chud\*`) and bitmaps, bent by the curvature in `ui\chud\globals`.

Halo 3 and ODST share this HUD system but lay their tags out differently. Their previews are still to come.

## The screen

- The **screen mode** menu picks fullscreen (16:9 or 4:3) or a split-screen share of the screen. Each mode has its own virtual screen, safe area and curvature from the globals, and a widget uses the placement made for that mode, falling back to its first.
- The **background** menu: Black (the default), the page's own colour, White or Green Screen.
- **Animations (experimental)** poses each widget by its active animation, at rest: a crosshair's pieces turned and faded as their animation says. Off, the HUD is laid out as Foundation shows it, unanimated. How the game turns some pieces is not settled yet.
- **Default State** puts the game state back to the starting one: holding a weapon in the right hand, unzoomed, in solo campaign.

Hover a widget to outline it with its name, and click to pick it; the outline stays on the picked widget.

## Game state

The right-hand side lists every state this HUD's widgets show and hide by. Tick one to put the game in that state. The screen mode's own states (`fullscreen wide` and so on) follow the screen mode menu.

Below that, **Widgets** lists every collection and widget. A widget the game state hides is dimmed; hover it to see which states it needs.

## What it reads

- A widget's placement, state, animation and render data come from the widget, or from the template tag it names, which wins.
- With Animations on, a widget's **active** animation poses it. An animation driven by an external input (a crosshair's bloom) is posed at that input's value, read as a share of a second along its keyframes; its position, turn, scale and fade apply.
- Game values the preview has no game for read at rest or full: no target, bloom, damage, heat or charge; ammo, health, shields and energy full. A meter whose maximum is in its scalar output E reads full.
- Colour outputs read the widget's custom colours, or the skin's colour of that name in the globals.

Text widgets are listed but not drawn yet.
