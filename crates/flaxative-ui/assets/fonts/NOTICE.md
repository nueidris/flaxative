# Font licences

The WOFF2 files in `files/` are Modified Versions of IBM Plex.

Copyright © 2017 IBM Corp. with Reserved Font Name "Plex".

IBM Plex is licensed under the SIL Open Font License, Version 1.1, reproduced in
`LICENSE-IBM-PLEX.txt`. That licence accompanies these files and applies to them.

## Modifications

Clause 3 of the licence reserves the name "Plex", so these Modified Versions do
not present it. The family, full, PostScript and typographic-family name records
were changed:

| Original | Modified Version |
| --- | --- |
| IBM Plex Sans | Fluxer Sans |
| IBM Plex Mono | Fluxer Mono |
| IBM Plex Sans Arabic | Fluxer Sans Arabic |
| IBM Plex Sans Devanagari | Fluxer Sans Devanagari |
| IBM Plex Sans Hebrew | Fluxer Sans Hebrew |
| IBM Plex Sans Thai Looped | Fluxer Sans Thai Looped |
| IBM Plex Sans JP | Fluxer Sans JP |
| IBM Plex Sans KR | Fluxer Sans KR |
| IBM Plex Sans SC | Fluxer Sans SC |
| IBM Plex Sans TC | Fluxer Sans TC |

The `gasp` table was normalised, and the JP, KR, SC and TC families were split
into subsets. The copyright, licence, trademark, manufacturer, designer and
vendor name records are unchanged.

## DM theme fonts

DM Sans and DM Mono under `dm-theme/` are licensed under SIL Open Font License 1.1, with their accompanying OFL notices. DM Sans was pinned from Google Fonts commit `5b35b7208dd4100571326fdf37f030b32a524232`, then instanced locally at optical size 12 and weights 300/400/500/600/700 using fontTools 4.63.0; family and weight metadata identify the static instances. DM Mono regular/medium and italic assets are unmodified from commit `986a8089ce76db1064d1baf745dcde8cde756f45`. No runtime network request or OS font installation is required.
