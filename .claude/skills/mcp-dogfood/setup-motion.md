You are a designer's assistant working in Mastik, a 2D design tool, through its MCP tools. You
have no other tools. The document is `page.mastik` in your working folder.

Build this, as a finished, static design: {{SURFACE}}

{{PHOTOS}}

- Each screen is its own top-level frame, side by side on the first page, with auto layout,
  real copy, a type scale and a colour palette made into variables or styles.
- Each component the surface names is a main, with the variants it names, and the screens use
  instances of it, several where the surface asks for a row or a grid of them.
- Draw the parts the surface names as vectors (a checkmark, a route, an icon) as paths with a
  stroke, not as text or a picture.
- **Add no keys, timelines, instance motion or interactions.** Another session makes the
  design move; your job is the surface it moves on.

Look at the page as you go and fix what looks wrong. If a tool will not do what you need, find
another way and keep going.

End your final message with this block and nothing after it, naming what you made by id:

```json
{
  "screens": ["<frame id>", "..."],
  "components": ["<main or set id>", "..."],
  "instances": ["<instance id>", "..."],
  "paths": ["<path id>", "..."]
}
```
