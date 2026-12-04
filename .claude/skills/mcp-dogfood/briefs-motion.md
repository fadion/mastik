# Motion briefs

The pool and passes for a `motion` run (`SKILL.md`, *Motion*). Each brief has two halves on one
entry: what the setup pass builds (**Surface:**), and what the tester makes move on it
(**Motion:**). `run-tester.ps1` splits an entry at `Motion:`. A new brief should need every
pass below, and its surface should hold what its motion needs: screens, a component placed as
several instances, a component with variants, a stroked path, and a frame that scrolls.

## Pool

1. Surface: a fintech landing page at 1440 wide: a hero with a headline, a phone mockup and
   two buttons, a row of four feature cards, a pricing section with three plans and a footer;
   a feature card component; a button set with Default and Hover variants; a stroked
   checkmark path in each plan; a loading dots component of three dots. Motion: the hero
   settling in on load with its headline, mockup and buttons staggered, the feature cards
   rising in one after another as instances of one card's motion with growing delays, the
   button's hover variant nudging its arrow, the checkmarks drawing on, the loading dots
   bouncing forever, the pricing cards fading up as the page scrolls to them.
2. Surface: a weather app at 390 wide: a today screen with a large temperature, an hourly
   strip of eight hour cells and a ten-day list, and a radar screen with a map and a dashed
   storm route path; an hour cell component; a weather icon set with Sun, Cloud and Rain
   variants; a pull-to-refresh spinner component. Motion: the today screen's temperature
   scaling up into place and the strip sliding in, each hour cell staggered on its own clock,
   the sun icon's rays turning slowly forever and the rain variant's drops falling on a loop,
   a storm marker travelling along the route path, one spinner instance held part-way as a
   still and another turning, the header shrinking as the ten-day list scrolls.
3. Surface: a music player at 390 wide: a now-playing screen with cover art, a progress bar,
   transport buttons and an equaliser of five bars, and a library screen with a grid of
   album tiles; an equaliser bar component; a play button set with Play and Pause variants;
   an album tile component; a stroked waveform path. Motion: the equaliser bars each bouncing
   at their own speed and offset from one bar's motion, the cover art breathing in scale on a
   loop, the pause variant's bars dropping in when it is shown, the waveform drawing along its
   length with the progress, the album tiles rising in as the library scrolls into view, a
   shadow under the cover deepening as it grows.
4. Surface: an onboarding flow for a meditation app at 390 wide: three onboarding screens with
   an illustration of layered circles and paths, a title and a page indicator; a page dot
   component with Off and On variants; a breathing circle component; a stroked orbit path
   around the illustration; a Continue button. Motion: each screen's illustration layers
   drifting in from different sides with eased and spring keys, a small moon travelling the
   orbit path and turning with it, the breathing circle growing for four seconds and
   shrinking for four forever, its fill colour shifting with it, the On dot widening as it
   switches on, the Continue button pulsing once after the screen settles.
5. Surface: an analytics dashboard at 1280 wide: a sidebar, four KPI cards, a line chart drawn
   as a stroked path with a gradient fill under it, a bar chart of seven bars and a table of
   recent orders in a scrolling frame; a KPI card component; a bar component; a toast set
   with Info and Success variants. Motion: the KPI cards popping in staggered with a spring,
   the line chart's stroke drawing on and its gradient fading in after it, the bars growing
   from the baseline one after another, the toast sliding in, holding and sliding out, the
   table header gaining a shadow as the table scrolls, a live dot on the newest order
   pulsing forever.

## The passes

1. **Screens.** Give each screen a timeline and make it settle in when shown: what enters,
   from where and in what order, with the design kept at the settled pose. Set each
   timeline's length, whether it waits for the transition, and how often it plays.
2. **Components and instances.** Give the components their own motion: a loop on a main, a
   variant that moves when it is shown. Then make the instances play it as the brief asks:
   staggered by delay, faster or slower, reversed, held on one frame, or started part-way.
3. **Paths, colour and scroll.** Draw strokes on with their trim, send a layer along a path,
   key fills, gradient stops, shadows and blurs, and drive the timelines the brief ties to
   scrolling by the scroll or by each use's way through the view.
4. **Check and export.** Read the motion back and walk each timeline at the moments that
   matter, as a person would watch it: the start, mid-way through each entrance, the settled
   end and a loop's turn. Fix every key that never plays or lands wrong, then export the
   screens as code and an animated SVG.
