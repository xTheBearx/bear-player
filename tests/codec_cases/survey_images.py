"""Raw pictures, stills and animation in the compatibility survey."""

from .survey_options import case

CASES = [
    # Raw and still
    case("raw420.y4m", v=["-c:v", "wrapped_avframe", "-pix_fmt", "yuv420p"]),
    case("raw422.y4m", v=["-pix_fmt", "yuv422p"]),
    case("raw444.y4m", v=["-pix_fmt", "yuv444p"]),
    case("raw420p10.y4m", "-strict", "-1", v=["-pix_fmt", "yuv420p10le"]),
    case("raw411.y4m", v=["-pix_fmt", "yuv411p"]),
    case("rawbgr.avi", v=["-c:v", "rawvideo", "-pix_fmt", "bgr24"], a=["-c:a",
         "pcm_s16le"]),
    case("rawi420.avi", v=["-c:v", "rawvideo", "-pix_fmt", "yuv420p"]),
    case("rawyuyv.avi", v=["-c:v", "rawvideo", "-pix_fmt", "yuyv422"]),
    case("raw422p10.y4m", "-strict", "-1", v=["-pix_fmt", "yuv422p10le"]),
    case("raw444p12.y4m", "-strict", "-1", v=["-pix_fmt", "yuv444p12le"]),
    case("rawnv12.avi", v=["-c:v", "rawvideo", "-pix_fmt", "nv12"]),
    case("rawuyvy.avi", v=["-c:v", "rawvideo", "-pix_fmt", "uyvy422"]),
    case("rawv210.avi", v=["-c:v", "v210"]),
    case("rawbgra.avi", v=["-c:v", "rawvideo", "-pix_fmt", "bgra"]),
    case("still.jpg", "-frames:v", "1", v=["-c:v", "mjpeg", "-q:v", "2"],
         tol="idct"),
    case("still-422.jpg", "-frames:v", "1",
         v=["-c:v", "mjpeg", "-pix_fmt", "yuvj422p", "-huffman", "optimal"],
             tol="idct",
         s="333x215"),
    case("still-444.jpg", "-frames:v", "1", v=["-c:v", "mjpeg", "-pix_fmt",
         "yuvj444p"], tol="idct",
         s="333x215"),
    case("still.png", "-frames:v", "1", v=["-c:v", "png"]),
    case("still16.png", "-frames:v", "1", v=["-c:v", "png", "-pix_fmt",
         "rgb48be"]),
    case("still.bmp", "-frames:v", "1", v=["-c:v", "bmp"]),
    case("still32.bmp", "-frames:v", "1", v=["-c:v", "bmp", "-pix_fmt",
         "bgra"]),
    case("anim.gif", v=["-c:v", "gif"], r=10),
]
