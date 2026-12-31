# Format references and open requests

This first survey uses [VLC desktop MIME registrations](https://github.com/videolan/vlc/blob/master/share/vlc.desktop.mimetypes) as a starting point. These describe file associations. VLC builds also have optional modules, platform-specific inputs and profile dependencies. This is not an exhaustive enumeration of VLC. The [playback table](DECODERS.md#playback) is authoritative for Bear Player.

## Documents wanted

- Highest priority if you have shareable copies or access pointers: ISO/IEC 14496-3 for AAC, 11172-3 and 13818-3 for MP3, 14496-12 and 14496-14 for BMFF/MP4. Catalog records found. Complete normative text and conformance vectors were not verified here. H.264 has a public ITU reference.
- No complete public decoder specification confirmed in this search for RealAudio, RealVideo, WMA variants, early WMV, ATRAC3, MLP/TrueHD, Monkey’s Audio, Shorten and ALAC. Partial descriptions, source distributions and container metadata alone do not describe every coding operation. VC-1 has SMPTE ST 421, separate from earlier WMV.
- Also looking for authoritative legacy references for RealPix, RAM, NSV, GVP, SHOUTcast Ultravox, ICY metadata, SWF, VobSub and Blu-ray PGS. Full DV and MXF standards may require publisher access.
- De facto formats such as SRT, SSA/ASS, M3U and PLS have useful descriptions and examples. No single complete normative standard was established for each. HLS only covers a particular extended M3U application.

These are search gaps, not claims that publications do not exist. Please provide document identifiers, public links or material you can share. Decoder implementation should use specifications and independently generated test vectors. Some decoders were nevertheless written with the source of FFmpeg as a reference. [DECODERS.md](DECODERS.md#numerical-data-and-references) names them.

## Reference index

Links include normative specifications, catalogs, manuals and secondary leads. A link does not imply verified full-text access or implemented support.

| Family | Reference |
|---|---|
| WAVE / BWF baseline | [RIFF and waveform specifications collected by McGill](https://www-mmsp.ece.mcgill.ca/Documents/AudioFormats/WAVE/WAVE.html) |
| PCM, A-law, μ-law | [ITU-T G.711 for companding](https://www.itu.int/ITU-T/recommendations/rec.aspx?rec=g.711) |
| AIFF | [Apple AIFF 1.3](https://mmsp.ece.mcgill.ca/Documents/AudioFormats/AIFF/Docs/AIFF-1.3.pdf#page=1) |
| AU / SND | [Secondary field reference](https://formats.kaitai.io/au/) |
| FLAC | [RFC 9639](https://datatracker.ietf.org/doc/html/rfc9639) |
| Ogg | [RFC 3533](https://www.rfc-editor.org/info/rfc3533/) |
| Ogg FLAC | [Xiph mapping](https://www.xiph.org/flac/ogg_mapping.html) |
| AVI | [Microsoft RIFF reference](https://learn.microsoft.com/en-us/windows/win32/directshow/avi-riff-file-reference) |
| Y4M | [MJPEGtools manual](https://www.gsp.com/cgi-bin/man.cgi?section=5&topic=yuv4mpeg) |
| JPEG / MJPEG | [ITU-T T.81 for individual frames](https://www.itu.int/rec/T-REC-T.81/en) |
| MOV | [Apple QuickTime file format](https://developer.apple.com/documentation/quicktime-file-format) |
| ISO BMFF | [ISO/IEC 14496-12](https://www.iso.org/obp/ui?_escaped_fragment_=iso%3Astd%3Aiso-iec%3A14496%3A-12%3Aed-8%3Av1%3Aen) |
| MP4 | [ISO/IEC 14496-14](https://www.iso.org/standard/79110.html) |
| EBML | [RFC 8794](https://www.rfc-editor.org/rfc/rfc8794.html) |
| Matroska | [RFC 9559](https://www.rfc-editor.org/info/rfc9559/) |
| Matroska track mappings | [IETF working draft](https://datatracker.ietf.org/doc/draft-ietf-cellar-codec/22/) |
| SRT | [Library of Congress description](https://www.loc.gov/preservation/digital/formats/fdd/fdd000569.shtml) |
| WebVTT | [W3C specification](https://www.w3.org/TR/webvtt/) |
| M3U | [Secondary reference](https://docs.fileformat.com/audio/m3u) |
| PLS | [Interoperability notes](https://emby.media/learn/articles/media-files/playlists-and-references/Media-PLS-Playlists.html) |
| SSA / ASS | [Community renderer project and documentation links](https://github.com/libass/libass/blob/master/README.md) |
| H.264 / AVC | [ITU-T H.264](https://www.itu.int/itu-t/recommendations/rec.aspx?rec=H.264) |
| AAC | [ISO/IEC 14496-3 MPEG-4 Audio](https://www.iso.org/standard/76383.html) |
| AAC MPEG-2 | [ISO/IEC 13818-7](https://www.iso.org/standard/43345.html) |
| MP1, MP2, MP3 | [ISO/IEC 11172-3](https://www.iso.org/standard/22412.html) |
| MPEG-2 audio extensions | [ISO/IEC 13818-3](https://www.iso.org/standard/26797.html?browse=tc) |
| MPEG-1 video | [ISO/IEC 11172-2](https://www.mpeg.org/standards/MPEG-1/2/) |
| MPEG-2 video | [ITU-T H.262](https://www.itu.int/ITU-T/recommendations/rec.aspx?lang=en&rec=11627) |
| MPEG systems / PS / TS | [ITU-T H.222.0 and ISO/IEC 13818-1](https://www.itu.int/itu-t/recommendations/rec.aspx?lang=en&rec=15171) |
| MPEG-4 Visual / DivX family | [ISO/IEC 14496-2](https://www.mpeg.org/standards/MPEG-4/2/) |
| H.263 | [ITU-T H.263](https://www.itu.int/itu-t/recommendations/rec.aspx?rec=H.263) |
| HEVC | [ITU-T H.265](https://www.itu.int/ITU-T/recommendations/rec.aspx?rec=H.265) |
| VVC | [ITU-T H.266](https://www.itu.int/ITU-T/Recommendations/rec.aspx?Rec=H.266) |
| WebM | [WebM guidelines](https://www.webmproject.org/code/specs/container/) |
| VP8 | [RFC 6386](https://www.rfc-editor.org/info/rfc6386/) |
| VP9 | [VP9 Bitstream and Decoding Process Specification v0.7](https://storage.googleapis.com/downloads.webmproject.org/docs/vp9/vp9-bitstream-specification-v0.7-20170222-draft.pdf) |
| AV1 | [AOMedia specification](https://aomedia.org/specifications/av1/) and [ISO BMFF binding](https://aomediacodec.github.io/av1-isobmff/v1.3.0.html) |
| Vorbis | [Xiph Vorbis I](https://xiph.org/vorbis/doc/Vorbis_I_spec.html) |
| Theora | [Xiph project resources](https://www.xiph.org/theora/) |
| Speex | [RFC 5574 packetization only](https://www.rfc-editor.org/pdfrfc/rfc5574.txt.pdf#page=3) |
| Opus | [RFC 6716](https://www.rfc-editor.org/rfc/rfc6716.html) |
| ALAC | [Apple cookie layout only](https://github.com/mikebrady/alac/blob/master/ALACMagicCookieDescription.txt) |
| WavPack | [WavPack 4 and 5 block format](https://www.wavpack.com/WavPack5FileFormat.pdf#page=1) |
| TTA | [Tau format description](https://tta.sourceforge.net/en/tta-format-description/) |
| Musepack | [SV8 container reference](https://mutagen-specs.readthedocs.io/en/latest/mpc/sv8.html) |
| Shorten | [Library of Congress inventory](https://www.loc.gov/preservation/digital/formats/fdd/fdd000199.shtml) |
| Monkey's Audio | [PRONOM inventory](https://pronom.nationalarchives.gov.uk/fmt/1086) |
| ADPCM | [RIFF waveform types](https://www.icculus.org/SDL_sound/downloads/external_documentation/wavecomp.htm) |
| G.726 | [ITU-T G.726](https://www.itu.int/itu-t/recommendations/rec.aspx?rec=924) |
| GSM | [ETSI TS 146 010](https://www.etsi.org/deliver/etsi_ts/146000_146099/146010/19.00.00_60/ts_146010v190000p.pdf#page=1) |
| AC-3 and E-AC-3 | [ETSI TS 102 366](https://www.etsi.org/deliver/etsi_ts/102300_102399/102366/01.04.01_60/ts_102366v010401p.pdf#page=21) |
| DTS | [ETSI TS 102 114](https://www.etsi.org/deliver/etsi_ts/102100_102199/102114/01.05.01_60/ts_102114v010501p.pdf#page=1) |
| MLP / TrueHD | [Dolby high-level description](https://developer.dolby.com/globalassets/technology/dolby-truehd/dolbytruehdhighlevelbitstreamdescription.pdf#page=34) |
| 3GP | [3GPP TS 26.244](https://portal.3gpp.org/desktopmodules/Specifications/SpecificationDetails.aspx?specificationId=1441) |
| 3G2 | [3GPP2 C.S0050](https://www.3gpp2.org/Public_html/Specs/C.S0050-B_v1.0_070521.pdf#page=15) |
| AMR / AMR-WB | [3GPP TS 26.090 and 26.190](https://portal.3gpp.org/desktopmodules/Specifications/SpecificationDetails.aspx?specificationId=1392) |
| ASF | [Microsoft revision 01.20.05, sections 3 and 5](https://exse.eyewated.com/fls/54b3ed95bbfb1a92.pdf) · [Archived Microsoft specification](https://legacyupdate.net/download-center/download/14995/advanced-systems-format-asf-specification) |
| WMA | [Microsoft audio decoder and format tags](https://learn.microsoft.com/en-us/windows/win32/medfound/windowsmediaaudiodecoder) · [Community notes](https://wiki.multimedia.cx/index.php/Windows_Media_Audio). Still seeking full bitstream specifications for Standard, Professional, Lossless and Voice. |
| WMA Professional and Lossless | [Microsoft encoder formats](https://learn.microsoft.com/en-us/windows/win32/medfound/windowsmediaaudioencoder) · [Lossless SDK guidance](https://learn.microsoft.com/en-us/windows/win32/wmformat/using-the-windows-media-audio-lossless-codec--deprecated). Still needed for interoperability testing are encoder-produced streams with original PCM and the arithmetic coding model for Lossless. |
| WMA Voice | [Microsoft encoder interface](https://learn.microsoft.com/en-us/windows/win32/medfound/windowsmediaaudiovoiceencoder) · [Voice modes](https://learn.microsoft.com/en-us/windows/win32/medfound/usingthewindowsmediaaudio9voicecodec) · [Community bitstream notes](https://wiki.multimedia.cx/index.php/Windows_Media_Audio_Voice). The notes describe packet structure and excitation coding. Complete spectral, gain and excitation tables are still needed. Check the speech selector against actual streams. In a synthetic mono test the independent decoder accepted a leading one for speech and identified zero as embedded WMA Professional, the reverse of the notes. |
| RealMedia | [Secondary reference](https://docs.fileformat.com/video/rm/) |
| DV | [ITU-R reference and IEC 61834 family](https://www.itu.int/dms_pubrec/itu-r/rec/bt/R-REC-BT.1618-0-200305-S%21%21PDF-E.pdf#page=48) |
| MXF | [SMPTE ST 377-1 catalog](https://www.intertekinform.com/en-us/standards/smpte-st-377-1-2019-1038086_saig_smpte_smpte_2821116/) |
| IFF ANIM | [Commodore IFF documentation](https://amiga.net.au/files/Tech_Amiga/Commodore_EA_IFF_85_Standard.pdf#page=96) |
| NSV | [Library of Congress inventory](https://www.loc.gov/preservation/digital/formats/fdd/fdd000608.shtml) |
| FLI, FLC | [FLIC reference](https://www.compuphase.com/flic.htm) |
| FLV | [Adobe FLV specification mirror](https://ossrs.io/lts/en-us/assets/files/flv_v10_1-5244d3059e5425eb03a15eb24537bd59.pdf#page=1) |
| MIDI | [MIDI Association file specification](https://midi.org/standard-midi-files) |
| MOD | [ProTracker secondary documentation](https://zxpress.ru/en/ezines/odyssey-paper/08/mod-file-format-specification-for-amiga-protracker-music-editor-complete-technical-documentation-of) |
| S3M | [Format notes mirror](https://github.com/reznet/S3MParser/blob/master/TECH.DOC) |
| IT | [Secondary overview](https://en.wikipedia.org/wiki/Impulse_Tracker) |
| XM | [Secondary overview](https://en.wikipedia.org/wiki/XM_%28file_format%29) |
| XSPF | [XSPF specification](https://www.xspf.org/spec) |
| ASX | [Secondary reference](https://fileformats.org/audio/playlist/asx/) |
| WPL | [PRONOM inventory](https://pronom.nationalarchives.gov.uk/fmt/589) |
| GVP | [Secondary overview](https://fileinfo.com/extension/gvp) |
| TTML | [W3C TTML2](https://www.w3.org/TR/ttml2/) |
| VobSub | [Secondary IDX reference](https://docs.fileformat.com/video/idx/) |
| DVD subpictures | [SPU commands and run lengths](https://dvd.sourceforge.net/dvdinfo/spu.html) |
| PGS display sets | [SUP packet layout](https://blog.thescorpius.com/index.php/2017/07/15/presentation-graphic-stream-sup-files-bluray-subtitle-format/) |
| PGS | [Secondary description](https://wearingmadeeasy.com/blog/understanding-pgs-subtitles/) |
| HLS | [RFC 8216](https://www.rfc-editor.org/info/rfc8216/) |
| DASH | [ISO/IEC 23009-1](https://www.iso.org/standard/23009-1) |
| RTSP | [RFC 2326](https://www.rfc-editor.org/rfc/rfc2326.html) |
| RTP | [RFC 3550](https://www.rfc-editor.org/info/rfc3550/) |
| SDP | [RFC 8866](https://www.rfc-editor.org/info/rfc8866/) |
| RTMP | [Adobe protocol mirror](https://rtmp.veriskope.com/pdf/rtmp_specification_1.0.pdf#page=3) |
| MMS | [Microsoft MS-MMSP](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-mmsp/01f2fe19-04a4-4b2a-ab81-6118b757c8d3) |
| ISO images | [ECMA-119](https://ecma-international.org/publications-and-standards/standards/ecma-119/) |
| GIF | [GIF89a](https://www.w3.org/Graphics/GIF/spec-gif89a.txt) |
| PNG compression | [RFC 1950 zlib](https://www.rfc-editor.org/rfc/rfc1950), [RFC 1951 DEFLATE](https://www.rfc-editor.org/rfc/rfc1951) |
| PNG | [W3C PNG](https://www.w3.org/TR/png/) |
| BMP | [Microsoft bitmap storage](https://learn.microsoft.com/en-us/windows/win32/gdi/bitmap-storage) |

Automatic colour selection follows [ITU-T H.273](https://www.itu.int/rec/T-REC-H.273), [BT.709](https://www.itu.int/rec/R-REC-BT.709) and [BT.2020](https://www.itu.int/rec/R-REC-BT.2020). See [BT.2100](https://www.itu.int/rec/R-REC-BT.2100) for the PQ and HLG transfer functions. The SDR highlight compression curve is a player setting chosen in code.

The live audio transport follows the [RTP audio/video profile, RFC 3551](https://www.rfc-editor.org/rfc/rfc3551.html).

UPnP browsing follows [ContentDirectory v4](https://openconnectivity.org/wp-content/uploads/2015/11/UPnP-av-ContentDirectory-v4-Service-20101231.pdf), using the version 1 Browse action and DIDL-Lite results.

DVD-Video navigation uses the public [IFO tables](https://dvd.sourceforge.net/dvdinfo/ifo.html), [program chains](https://dvd.sourceforge.net/dvdinfo/pgc.html), [presentation control information](https://dvd.sourceforge.net/dvdinfo/pci_pkt.html) and [VM instruction descriptions](https://dvd.sourceforge.net/dvdinfo/vmi.html). These are secondary references. The full DVD-Video specification remains needed for conformance.

H.264 over RTP follows [RFC 6184](https://www.rfc-editor.org/rfc/rfc6184.html), single NAL and non-interleaved modes.
