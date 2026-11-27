# The bundled math font

`latinmodern-math.otf` is **Latin Modern Math** 1.959 by the GUST e-foundry
(B. Jackowski, P. Strzelczyk, P. Pianowski), from
<https://www.gust.org.pl/projects/e-foundry/lm-math>. The file is not
changed and not subsetted (734 KB).

Licence: the **GUST Font License** (`GUST-FONT-LICENSE.txt`). It is the
LaTeX Project Public License 1.3c or later with one request: a changed
font should get a new name. `MANIFEST-Latin-Modern-Math.txt` and
`README-Latin-Modern-Math.txt` are the files that come with the font.

rf-math builds the font into the program only with the Cargo feature
`bundled-font` (on by default). An app can use any other OpenType font
with a `MATH` table instead: see "Math" in
`docs/guide/charts-and-markdown.md`.
