// VC-1: Simple, Main and Advanced profiles of SMPTE ST 421, with progressive
// pictures, interlaced frames and field pairs. Books 91..=122 hold the
// numeric assignments shared with WMV1 and WMV2.
use super::{Bits, FROM_LEFT, FROM_TOP, INTER, SCAN};
use crate::{Media, bits::Lookup, color::Chroma};
use std::sync::{Arc, LazyLock};
// ST 421 tables 152–159: one vector per macroblock of a field.
const FIELD_ONE: [[u32; 6]; 8] = [
    [32, 33, 3, 9, 5, 17],
    [32, 33, 3, 5, 9, 17],
    [48, 49, 7, 2, 25, 13],
    [52, 53, 7, 27, 2, 12],
    [20, 21, 6, 11, 7, 4],
    [20, 21, 11, 6, 4, 7],
    [32, 33, 9, 17, 3, 5],
    [48, 49, 25, 13, 7, 2],
];
// Tables 144–151, one or four vectors.
const FIELD_MIXED: [[u32; 8]; 8] = [
    [80, 81, 7, 11, 4, 21, 41, 6],
    [40, 41, 11, 14, 15, 4, 21, 6],
    [80, 81, 21, 11, 4, 7, 41, 6],
    [120, 121, 31, 12, 13, 14, 61, 2],
    [116, 117, 59, 30, 31, 6, 28, 2],
    [120, 121, 61, 13, 14, 2, 31, 12],
    [48, 49, 14, 15, 4, 5, 25, 13],
    [120, 121, 2, 13, 14, 61, 12, 31],
];
const WIDTHS: [[usize; 2]; 4] = [[9, 8], [10, 9], [12, 10], [13, 11]];
// Tables 124–131, coded block patterns of interlaced pictures.
const INTER_CBP: [[u32; 64]; 8] = [
    [
        0, 44826, 44827, 22412, 656, 2728, 2729, 11207, 657, 2730, 2731, 5600, 330, 662, 663, 701,
        658, 2732, 2733, 5601, 664, 1330, 1331, 1401, 1332, 2666, 2667, 2812, 334, 320, 321, 171,
        659, 2734, 2735, 5602, 1334, 2670, 2671, 2813, 670, 1342, 1343, 1407, 336, 322, 323, 172,
        337, 676, 677, 702, 339, 324, 325, 173, 340, 326, 327, 174, 11, 8, 9, 3,
    ],
    [
        0, 193, 194, 768, 195, 392, 393, 769, 197, 396, 397, 770, 80, 162, 163, 164, 199, 144, 145,
        771, 165, 344, 345, 346, 347, 602, 603, 604, 76, 176, 177, 89, 73, 148, 149, 300, 348, 605,
        606, 607, 166, 349, 350, 351, 77, 180, 181, 91, 84, 167, 170, 171, 78, 184, 185, 93, 79,
        188, 189, 95, 13, 25, 8, 7,
    ],
    [
        0, 114, 115, 58, 102, 484, 485, 998, 103, 486, 487, 999, 46, 227, 236, 247, 104, 488, 489,
        1000, 251, 474, 475, 492, 501, 952, 953, 986, 97, 203, 212, 107, 105, 490, 491, 1001, 202,
        954, 955, 987, 96, 478, 479, 498, 98, 213, 216, 109, 47, 240, 241, 248, 99, 217, 220, 111,
        100, 221, 226, 112, 10, 63, 22, 4,
    ],
    [
        0, 104, 105, 413, 16, 1002, 1003, 1004, 17, 1005, 1006, 1007, 21, 496, 497, 187, 18, 1008,
        1009, 1010, 127, 860, 861, 409, 80, 2000, 2001, 816, 47, 414, 415, 507, 19, 1011, 1012,
        1013, 81, 2002, 2003, 817, 41, 862, 863, 412, 48, 424, 425, 184, 22, 498, 499, 205, 49,
        426, 427, 185, 50, 428, 429, 186, 14, 54, 55, 30,
    ],
    [
        0, 124, 125, 63, 42, 225, 226, 130, 43, 227, 228, 131, 39, 67, 68, 75, 44, 229, 230, 132,
        82, 138, 139, 148, 155, 280, 281, 308, 108, 231, 232, 117, 45, 233, 236, 133, 224, 282,
        283, 309, 83, 142, 143, 149, 109, 237, 238, 120, 40, 72, 73, 76, 110, 239, 242, 122, 111,
        243, 64, 123, 23, 52, 53, 12,
    ],
    [
        0, 120, 121, 413, 26, 401, 402, 403, 27, 404, 405, 406, 19, 494, 495, 182, 28, 407, 408,
        409, 40, 996, 997, 362, 88, 1996, 1997, 726, 46, 414, 415, 501, 29, 410, 411, 412, 89,
        1998, 1999, 727, 41, 1000, 1001, 400, 47, 488, 489, 502, 21, 496, 497, 183, 48, 490, 491,
        503, 49, 492, 493, 180, 8, 126, 127, 18,
    ],
    [
        0, 124, 125, 975, 8, 447, 480, 1020, 9, 481, 482, 1021, 25, 1009, 1010, 1011, 10, 483, 484,
        1022, 49, 2030, 2031, 2032, 97, 4066, 4067, 4068, 56, 2039, 2046, 2047, 11, 485, 486, 384,
        110, 4069, 4070, 4071, 54, 2036, 2037, 2038, 57, 770, 771, 772, 26, 1012, 1013, 1014, 58,
        773, 774, 775, 59, 888, 889, 974, 61, 445, 446, 1008,
    ],
    [
        0, 67, 68, 1462, 12, 174, 175, 142, 13, 176, 177, 143, 19, 266, 267, 276, 14, 178, 179,
        144, 37, 560, 561, 562, 73, 1126, 1127, 1128, 93, 1463, 1464, 1465, 15, 180, 181, 145, 86,
        1129, 1130, 1131, 42, 566, 567, 728, 94, 1466, 1467, 1468, 20, 277, 278, 279, 95, 1469,
        1470, 1471, 32, 528, 529, 530, 92, 729, 730, 531,
    ],
];
// Tables 116–119, four motion vector presence flags.
const QUAD_MASK: [[u32; 16]; 4] = [
    [
        46, 122, 123, 57, 44, 58, 47, 31, 45, 56, 59, 8, 60, 9, 10, 6,
    ],
    [
        24, 50, 51, 20, 52, 21, 62, 27, 53, 63, 22, 28, 23, 29, 30, 4,
    ],
    [
        31, 22, 23, 18, 24, 19, 60, 25, 26, 61, 20, 27, 21, 28, 29, 8,
    ],
    [
        4, 27, 28, 20, 29, 21, 62, 48, 30, 63, 22, 49, 23, 50, 51, 26,
    ],
];
// Tables 120–123, two flags.
const PAIR_MASK: [[u32; 4]; 4] = [[6, 5, 4, 7], [3, 4, 10, 11], [10, 4, 11, 3], [3, 11, 10, 4]];
// Tables 164–167 and 160–163, macroblock modes of interlaced frames.
const INTER_ONE: [[u32; 9]; 4] = [
    [25, 54, 4, 49, 48, 26, 5, 7, 55],
    [15, 16, 69, 6, 9, 5, 14, 35, 68],
    [5, 4, 26, 55, 108, 24, 7, 25, 109],
    [23, 353, 3, 10, 177, 45, 89, 4, 352],
];
const INTER_FOUR: [[u32; 15]; 4] = [
    [
        54, 49, 4, 111, 96, 26, 5, 7, 195, 389, 388, 220, 51, 221, 50,
    ],
    [
        11, 109, 8, 15, 55, 14, 9, 10, 26, 103, 108, 24, 50, 205, 204,
    ],
    [31, 14, 60, 41, 169, 22, 6, 47, 46, 40, 168, 61, 4, 85, 43],
    [
        23, 710, 3, 10, 705, 45, 89, 4, 353, 5695, 354, 1422, 2846, 704, 5694,
    ],
];
// Tables 140–143, vectors with one reference field.
const IMV: [[u32; 72]; 4] = [
    [
        13, 28, 62, 50, 44, 116, 245, 240, 4, 24, 59, 40, 93, 252, 470, 990, 943, 21, 91, 102, 94,
        82, 246, 333, 1014, 1012, 121, 383, 167, 234, 241, 181, 369, 360, 988, 103, 371, 511, 488,
        489, 382, 1017, 1013, 1021, 190, 1482, 2041, 332, 361, 1018, 991, 1015, 368, 989, 11853,
        5927, 2962, 1480, 1483, 2040, 942, 1016, 1019, 189646, 189647, 94816, 94817, 94818, 94819,
        94820, 94821, 94822,
    ],
    [
        15, 9, 23, 54, 33, 197, 280, 1718, 14, 20, 55, 48, 105, 172, 858, 1126, 4510, 25, 104, 87,
        32, 106, 68, 347, 693, 2254, 22, 196, 143, 198, 142, 428, 562, 567, 12779, 42, 282, 799,
        278, 276, 555, 1384, 1109, 25557, 215, 559, 566, 558, 1385, 1108, 3195, 4511, 27517, 398,
        6878, 3193, 3438, 6388, 13759, 3192, 25556, 110065, 55033, 1761038, 1761039, 880512,
        880513, 880514, 880515, 880516, 880517, 880518,
    ],
    [
        10, 22, 23, 29, 39, 112, 511, 1008, 6, 16, 37, 57, 62, 71, 227, 509, 291, 30, 155, 154, 70,
        73, 152, 453, 307, 1009, 34, 2043, 1011, 290, 1020, 578, 3619, 1155, 3616, 253, 576, 579,
        2020, 2021, 2449, 8169, 2309, 4616, 508, 3620, 3618, 2448, 3622, 4085, 7243, 16336, 36941,
        613, 7234, 1225, 3623, 7235, 7242, 36942, 16337, 36943, 9234, 591054, 591055, 295520,
        295521, 295522, 295523, 295524, 295525, 295526,
    ],
    [
        29, 17, 20, 16, 55, 37, 255, 205, 11, 49, 126, 123, 87, 231, 202, 451, 498, 26, 108, 114,
        125, 85, 168, 403, 460, 406, 19, 245, 96, 109, 97, 169, 400, 976, 1019, 60, 204, 224, 73,
        72, 173, 415, 1018, 829, 113, 508, 344, 402, 496, 497, 461, 901, 1381, 206, 401, 489, 900,
        977, 998, 407, 999, 691, 828, 22094, 22095, 11040, 11041, 11042, 11043, 11044, 11045,
        11046,
    ],
];
// Tables 132–139, vectors with two reference fields.
const FIELD_MV: [[u32; 126]; 8] = [
    [
        28, 60, 43, 32, 78, 170, 336, 1896, 6, 58, 36, 122, 93, 236, 495, 956, 1375, 31, 35, 92,
        77, 139, 318, 679, 1350, 2457, 22, 95, 68, 188, 135, 958, 651, 1068, 6067, 37, 475, 342,
        492, 338, 957, 632, 1231, 5491, 41, 163, 493, 152, 134, 324, 757, 633, 3794, 238, 555,
        1373, 535, 1919, 1348, 1230, 1064, 4267, 80, 949, 759, 678, 635, 552, 1517, 1513, 3837,
        132, 1269, 1065, 2698, 2699, 2703, 7673, 4917, 24197, 494, 2749, 1067, 3032, 3025, 2456,
        2537, 5405, 4276, 319, 5205, 2603, 2601, 5201, 5496, 6066, 5488, 8533, 306, 5072, 2132,
        3795, 5489, 5204, 4916, 15345, 4279, 553, 24196, 8556, 2459, 15344, 5497, 12099, 4277,
        10401, 554, 8557, 10400, 6048, 5073, 10981, 8532, 10980, 10809, 10808,
    ],
    [
        11, 25, 54, 80, 471, 1845, 3444, 3413, 4, 61, 41, 87, 172, 429, 1908, 3763, 3447, 31, 56,
        42, 110, 162, 892, 7803, 15241, 13784, 24, 116, 237, 163, 962, 1910, 2771, 15434, 29450,
        52, 234, 242, 236, 483, 923, 3903, 15600, 11073, 114, 486, 480, 463, 427, 924, 1707, 7723,
        13785, 239, 963, 431, 447, 428, 893, 3811, 7721, 14724, 212, 693, 890, 941, 921, 888, 1880,
        2770, 15435, 347, 1704, 1841, 1928, 1931, 1904, 3859, 7363, 15601, 953, 3567, 3896, 1778,
        1851, 1721, 3819, 3440, 7716, 1949, 5538, 5539, 7805, 3566, 3897, 3412, 6821, 6820, 1911,
        15605, 7118, 7801, 3680, 3700, 3818, 7804, 7525, 1782, 13786, 15240, 5537, 15604, 3558,
        7720, 3445, 7524, 1844, 29451, 13787, 11072, 7119, 7621, 7722, 3701, 3441, 3411,
    ],
    [
        20, 18, 48, 35, 87, 197, 318, 638, 7, 34, 104, 94, 85, 199, 130, 845, 608, 27, 102, 100,
        84, 178, 367, 707, 3377, 5861, 53, 191, 173, 129, 830, 733, 1270, 2821, 4913, 46, 131, 180,
        179, 154, 842, 709, 1268, 5860, 33, 316, 381, 397, 413, 305, 622, 1686, 1229, 101, 841,
        306, 393, 310, 392, 623, 515, 2845, 78, 1450, 1662, 609, 846, 847, 615, 1279, 1411, 182,
        2903, 1269, 710, 706, 1689, 793, 1585, 2896, 172, 1423, 3376, 1687, 1028, 1464, 704, 1658,
        2833, 412, 5665, 2457, 2844, 1271, 3043, 2902, 1417, 1029, 363, 6338, 4912, 3327, 3312,
        2897, 3314, 1522, 2931, 256, 11329, 6339, 6636, 3042, 2820, 3319, 3313, 1520, 840, 11328,
        6637, 6336, 6337, 3315, 3326, 1278, 1523, 1449,
    ],
    [
        8, 20, 111, 210, 144, 685, 3339, 2448, 7, 54, 39, 77, 443, 883, 1225, 3343, 14124, 11, 49,
        37, 195, 291, 587, 4910, 28251, 9346, 25, 106, 84, 170, 776, 3530, 9818, 24886, 24882, 43,
        147, 193, 440, 884, 768, 13530, 49230, 13367, 107, 389, 423, 416, 844, 1690, 4908, 24883,
        13354, 209, 1668, 684, 770, 581, 580, 6171, 9822, 19639, 152, 3340, 1554, 1764, 1539, 1172,
        2338, 6170, 9813, 307, 2746, 4678, 4674, 6766, 3084, 6152, 24884, 49231, 885, 3077, 4679,
        2346, 6676, 2747, 2449, 6223, 13368, 687, 7063, 9347, 13371, 4907, 4675, 13355, 18776,
        27071, 585, 6764, 13531, 9389, 13534, 6222, 13364, 4695, 28250, 1543, 13365, 13369, 19638,
        13370, 2452, 9812, 24885, 54140, 1372, 4672, 12306, 54141, 18777, 12440, 13366, 9823,
        24614, 24887,
    ],
    [
        21, 57, 54, 49, 126, 222, 495, 482, 4, 121, 107, 102, 104, 82, 450, 749, 1309, 29, 113,
        106, 101, 96, 220, 1005, 1613, 3952, 22, 250, 224, 207, 200, 185, 902, 1555, 7878, 47, 166,
        223, 245, 240, 167, 987, 1990, 3983, 127, 422, 496, 186, 210, 206, 483, 985, 1807, 80, 989,
        423, 503, 162, 402, 1988, 1775, 3938, 249, 655, 986, 391, 488, 442, 886, 750, 1968, 389,
        1305, 1806, 776, 978, 780, 3955, 3108, 3124, 369, 3549, 1473, 1959, 807, 653, 1563, 4018,
        1503, 2008, 5988, 7908, 2995, 3917, 1496, 3548, 6218, 3225, 1989, 15758, 5989, 3125, 3953,
        1474, 1304, 3004, 2945, 2951, 64307, 12439, 12438, 16077, 7833, 7964, 7965, 7909, 1308,
        64306, 32152, 15759, 7832, 8039, 3005, 2944, 3224, 2950,
    ],
    [
        29, 48, 110, 121, 77, 244, 493, 438, 5, 18, 32, 112, 105, 240, 499, 396, 870, 25, 115, 248,
        134, 452, 267, 867, 1228, 3518, 63, 111, 228, 152, 454, 266, 866, 1728, 7923, 39, 143, 483,
        458, 434, 911, 1966, 3935, 7249, 53, 199, 494, 482, 490, 265, 874, 1731, 3485, 125, 264,
        985, 306, 270, 878, 1836, 3675, 14699, 34, 271, 984, 397, 436, 996, 615, 1815, 3988, 98,
        1982, 1813, 564, 567, 1758, 1132, 7934, 9836, 104, 1995, 1964, 565, 875, 1981, 1729, 3628,
        15870, 142, 3486, 3519, 2266, 3625, 3460, 7863, 6922, 9837, 140, 3966, 3484, 3960, 3934,
        3930, 3629, 4919, 4916, 919, 15959, 15844, 14698, 15958, 7248, 6975, 15956, 6923, 910,
        4534, 15957, 7348, 6974, 7862, 15845, 15871, 4917, 4535,
    ],
    [
        9, 43, 89, 367, 554, 1141, 6123, 4451, 3, 46, 90, 190, 284, 557, 4452, 6124, 4453, 20, 70,
        182, 383, 686, 4440, 4444, 17773, 3134736, 16, 68, 379, 755, 571, 6125, 8883, 8908, 17774,
        88, 574, 279, 286, 687, 9207, 17775, 8909, 3134737, 84, 685, 682, 276, 680, 1363, 2280,
        4606, 11727, 376, 1464, 1362, 2302, 2737, 4445, 4448, 3134738, 3134739, 378, 2736, 1509,
        2281, 2300, 5862, 11720, 17796, 3134740, 683, 11742, 1369, 3060, 11721, 11722, 4602,
        3134741, 3134742, 764, 4607, 1508, 2223, 4442, 4455, 11723, 17797, 3134743, 3063, 48981,
        3134744, 11740, 17798, 48982, 3134745, 48983, 3134746, 1466, 17799, 17800, 11743, 8882,
        3134747, 11726, 9206, 3134748, 12244, 3134749, 3134750, 3134751, 1567360, 1567361, 17772,
        1567362, 1567363, 2934, 17801, 17802, 1567364, 1567365, 11741, 1567366, 1567367, 17803,
        97961,
    ],
    [
        7, 46, 79, 382, 610, 1222, 11481, 9790, 6, 18, 32, 88, 268, 617, 1081, 9991, 19582, 10, 45,
        155, 271, 1434, 5703, 39479, 1263300, 78957, 17, 94, 383, 266, 1249, 5729, 11492, 1263301,
        1263302, 157, 304, 269, 715, 1433, 2848, 4238, 91438, 1263303, 190, 313, 309, 307, 1439,
        2496, 11482, 1263304, 1263305, 267, 1232, 1438, 1058, 1080, 2446, 4894, 45716, 16956, 306,
        530, 531, 625, 1437, 1056, 11399, 11456, 1263306, 2872, 5715, 2466, 2858, 2850, 11495,
        4228, 8479, 1263307, 2853, 5705, 2859, 2167, 5704, 5698, 11398, 11404, 1263308, 1082,
        22967, 2115, 2855, 4236, 4237, 11405, 1263309, 1263310, 2871, 11493, 4229, 2854, 4935,
        11428, 19583, 19738, 1263311, 2856, 631648, 631649, 11480, 9868, 45717, 45718, 91439,
        91864, 2865, 9990, 16957, 2166, 11457, 4994, 11494, 91865, 91866, 91867,
    ],
];
// Tables 54–56, the transform of the first block. The upper half applies to
// the whole macroblock.
const FIRST_SHAPE: [[u32; 16]; 3] = [
    [
        7, 110, 223, 4, 54, 53, 5, 12, 52, 1777, 889, 891, 7104, 7105, 3553, 890,
    ],
    [
        14, 22, 19, 23, 31, 30, 8, 10, 6, 148, 145, 75, 73, 289, 149, 288,
    ],
    [
        14, 8, 30, 37, 10, 11, 19, 31, 6, 1153, 289, 73, 2305, 577, 145, 2304,
    ],
];
// Tables 62–64, further blocks.
const NEXT_SHAPE: [[u32; 8]; 3] = [
    [7, 49, 48, 4, 50, 51, 5, 13],
    [7, 24, 25, 11, 8, 9, 13, 10],
    [5, 12, 27, 26, 14, 15, 8, 9],
];
// Tables 65–67, coded 4 x 4 blocks.
const PARTS: [[u32; 15]; 3] = [
    [46, 44, 39, 43, 41, 90, 18, 42, 91, 40, 16, 38, 17, 47, 3],
    [30, 8, 24, 31, 26, 36, 55, 29, 37, 25, 57, 19, 56, 54, 5],
    [13, 14, 18, 10, 24, 32, 60, 11, 33, 19, 61, 17, 51, 50, 31],
];
/// Transform size and coded part of each code.
const SHAPE: [(usize, usize); 8] = [
    (0, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 0),
];
// Table 242.
const INTER_SCAN: [usize; 64] = [
    0, 8, 1, 16, 24, 9, 2, 32, 40, 48, 56, 17, 10, 3, 25, 18, 11, 4, 33, 41, 49, 57, 26, 34, 42,
    50, 58, 19, 12, 5, 27, 20, 13, 6, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 51, 59, 60, 52, 44,
    37, 30, 23, 31, 38, 45, 53, 61, 62, 54, 46, 39, 47, 55, 63,
];

type Vector = [i32; 2];
struct Codes {
    books: Vec<Lookup>,
    field_one: Vec<Lookup>,
    field_mixed: Vec<Lookup>,
    pattern: Vec<Lookup>,
    quad: Vec<Lookup>,
    pair: Vec<Lookup>,
    one: Vec<Lookup>,
    four: Vec<Lookup>,
    single: Vec<Lookup>,
    double: Vec<Lookup>,
    first: Vec<Lookup>,
    next: Vec<Lookup>,
    parts: Vec<Lookup>,
}
fn lookups<const N: usize>(tables: &'static [[u32; N]]) -> Vec<Lookup> {
    tables.iter().map(|t| Lookup::codes(t)).collect()
}
static CODES: LazyLock<Codes> = LazyLock::new(|| Codes {
    books: (91..=122).map(Lookup::book).collect(),
    field_one: lookups(&FIELD_ONE),
    field_mixed: lookups(&FIELD_MIXED),
    pattern: lookups(&INTER_CBP),
    quad: lookups(&QUAD_MASK),
    pair: lookups(&PAIR_MASK),
    one: lookups(&INTER_ONE),
    four: lookups(&INTER_FOUR),
    single: lookups(&IMV),
    double: lookups(&FIELD_MV),
    first: lookups(&FIRST_SHAPE),
    next: lookups(&NEXT_SHAPE),
    parts: lookups(&PARTS),
});
fn book(b: &mut Bits, n: usize) -> Option<usize> {
    CODES.books[n - 91].read(b)
}
// The codes 0, 10 and 11, as well as unary numbers up to a limit.
fn table(b: &mut Bits) -> Option<usize> {
    unary(b, true, 2)
}
fn unary(b: &mut Bits, more: bool, limit: usize) -> Option<usize> {
    let mut n = 0;
    while n < limit && b.flag()? == more {
        n += 1
    }
    Some(n)
}
// The six-bit tile VLC was checked against all 64 equivalent RAW masks
// on a 3x2 macroblock picture. Two-set-bit masks occur in numeric order.
fn tile(b: &mut Bits) -> Option<u8> {
    const PAIRS: [u8; 15] = [3, 5, 6, 9, 10, 12, 17, 18, 20, 24, 33, 34, 36, 40, 48];
    if b.flag()? {
        return Some(0);
    }
    match b.get(3)? {
        0 => PAIRS.get(b.get(4)?).copied(),
        1 => match b.get(2)? {
            3 => Some(63),
            2 => {
                let i = b.get(3)?;
                if i >= 2 {
                    Some(63 ^ (1 << (i - 2)))
                } else if i == 0 {
                    Some(63 ^ PAIRS.get(b.get(4)?)?)
                } else {
                    None
                }
            }
            v => {
                let x = ((v << 4) | b.get(4)?) as u8;
                match x.count_ones() {
                    2 => Some(x | 32),
                    3 => Some(x),
                    _ => None,
                }
            }
        },
        code => Some(1 << (code - 2)),
    }
}

fn group(b: &mut Bits, flags: &mut [bool], start: usize, step: usize, count: usize) -> Option<()> {
    if b.flag()? {
        for i in 0..count {
            flags[start + i * step] ^= b.flag()?
        }
    }
    Some(())
}

// None denotes RAW coding, which stores the flags inside macroblocks.
fn bitplane(b: &mut Bits, mw: usize, mh: usize) -> Option<Option<Vec<bool>>> {
    let invert = b.flag()?;
    let (mode, diff) = match b.get(2)? {
        0 if b.flag()? => (2, true),
        0 if b.flag()? => (3, true),
        0 => return Some(None),
        1 => (b.get(1)?, false),
        n => (n, false),
    };
    let mut flags = vec![invert && !diff; mw * mh];
    match mode {
        0 => {
            for y in 0..mh {
                group(b, &mut flags, y * mw, 1, mw)?
            }
        }
        1 => {
            for x in 0..mw {
                group(b, &mut flags, x, mw, mh)?
            }
        }
        2 => {
            let first = flags.len() % 2;
            if first == 1 {
                flags[0] ^= b.flag()?
            }
            for pair in flags[first..].chunks_exact_mut(2) {
                if b.flag()? {
                    if b.flag()? {
                        pair[0] ^= true;
                        pair[1] ^= true
                    } else {
                        pair[b.get(1)?] ^= true
                    }
                }
            }
        }
        _ => {
            let (tw, th) = if mh % 3 == 0 && mw % 3 != 0 {
                (2, 3)
            } else {
                (3, 2)
            };
            let (rx, ry) = (mw % tw, mh % th);
            for y in (ry..mh).step_by(th) {
                for x in (rx..mw).step_by(tw) {
                    let mask = tile(b)?;
                    for k in 0..6 {
                        flags[(y + k / tw) * mw + x + k % tw] ^= mask & (1 << k) != 0
                    }
                }
            }
            for x in 0..rx {
                group(b, &mut flags, x, mw, mh)?
            }
            if ry != 0 && mw > rx {
                group(b, &mut flags, rx, 1, mw - rx)?
            }
        }
    }
    if diff {
        for i in 0..flags.len() {
            let pred = if i == 0 {
                invert
            } else if i < mw {
                flags[i - 1]
            } else if i % mw == 0 {
                flags[i - mw]
            } else if flags[i - 1] == flags[i - mw] {
                flags[i - 1]
            } else {
                invert
            };
            flags[i] ^= pred;
        }
    }
    Some(Some(flags))
}

// ST 421 sections 7.1.1.31 and 7.1.3.4. Boundary bits run clockwise
// from the left. Only the two all-macroblock profiles consume MQDIFF.
#[derive(Clone, Copy)]
enum QuantMap {
    Implicit(usize),
    Fixed,
    Boundary(usize, usize),
    Binary(usize),
    Explicit,
}
impl QuantMap {
    fn read(b: &mut Bits, mode: usize, q: usize) -> Option<Self> {
        let edges = match mode {
            0 => return Some(Self::Fixed),
            1 if !b.flag()? => return Some(Self::Fixed),
            1 => match b.get(2)? {
                0 => 15,
                1 => [3, 6, 12, 9][b.get(2)?],
                2 => 1 << b.get(2)?,
                _ if b.flag()? => 0,
                _ => return Some(Self::Explicit),
            },
            2 => return Some(Self::Implicit(Self::delta(b, q + 1)?)),
            _ => return None,
        };
        let alt = Self::delta(b, q + 1)?;
        Some(if edges == 0 {
            Self::Binary(alt)
        } else {
            Self::Boundary(edges, alt)
        })
    }
    fn delta(b: &mut Bits, base: usize) -> Option<usize> {
        let diff = b.get(3)?;
        let n = if diff == 7 { b.get(5)? } else { base + diff };
        (1..=31).contains(&n).then_some(n)
    }
    fn block(
        self,
        b: &mut Bits,
        q: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> Option<usize> {
        match self {
            Self::Fixed => Some(q),
            Self::Binary(alt) => Some(if b.flag()? { alt } else { q }),
            Self::Explicit => Self::delta(b, q),
            Self::Implicit(alt) => Some(if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
                alt
            } else {
                q
            }),
            Self::Boundary(mask, alt) => {
                let edges = (x == 0) as usize
                    | ((y == 0) as usize) << 1
                    | ((x + 1 == w) as usize) << 2
                    | ((y + 1 == h) as usize) << 3;
                Some(if edges & mask != 0 { alt } else { q })
            }
        }
    }
}

fn scan(kind: usize, advanced: bool) -> &'static [usize] {
    match (kind, advanced) {
        (0, _) => &INTER,
        (1, false) => &[
            0, 1, 2, 8, 3, 9, 10, 16, 4, 11, 17, 24, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28,
            14, 22, 29, 7, 30, 15, 23, 31,
        ],
        (2, false) => &[
            0, 4, 1, 8, 5, 12, 9, 2, 16, 6, 13, 20, 10, 24, 17, 14, 28, 21, 18, 3, 25, 29, 7, 22,
            11, 26, 15, 30, 19, 23, 27, 31,
        ],
        (1, true) => &[
            0, 8, 1, 16, 2, 9, 10, 3, 24, 17, 4, 11, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28,
            14, 22, 29, 7, 30, 15, 23, 31,
        ],
        (2, true) => &[
            0, 1, 4, 2, 5, 8, 9, 12, 6, 16, 13, 10, 20, 3, 17, 14, 24, 7, 28, 21, 18, 25, 29, 22,
            11, 26, 15, 30, 19, 23, 27, 31,
        ],
        _ => &[0, 4, 8, 1, 5, 12, 9, 2, 6, 10, 13, 3, 7, 14, 11, 15],
    }
}

// ST 421, section 8.6. Test the third pair first. A successful
// gradient test enables its neighbours even if the correction rounds to zero.
fn smooth(p: &mut [u8], i: usize, d: usize, q: i32) -> bool {
    let gradient = |k: usize| {
        let at = |n: usize| p[k + n * d] as i32;
        (2 * (at(0) - at(3)) - 5 * (at(1) - at(2)) + 4) >> 3
    };
    let center = gradient(i - 2 * d);
    let side = gradient(i - 4 * d).abs().min(gradient(i).abs());
    let a = p[i - d] as i32;
    let b = p[i] as i32;
    let limit = (a - b) / 2;
    if center.abs() >= q || side >= center.abs() || limit == 0 {
        return false;
    }
    let correction = (5 * (side * center.signum() - center) / 8).clamp(limit.min(0), limit.max(0));
    p[i - d] = (a - correction) as u8;
    p[i] = (b + correction) as u8;
    true
}
// The edges of blocks of 8 by 8 in progressive pictures and fields come
// before those between transforms, section 8.6.2, first across lines.
fn filter_edges(
    p: &mut [u8],
    line: usize,
    (cols, rows): (usize, std::ops::Range<usize>),
    q: usize,
    blocks: &[Edge],
    all: bool,
) {
    for vertical in [false, true] {
        let (dx, dy, across, along) = if vertical {
            (1, 0, 1, line)
        } else {
            (0, 1, line, 1)
        };
        for inner in [false, true] {
            if inner && blocks.is_empty() {
                continue;
            }
            for y in rows.start + if inner { 0 } else { dy }..rows.end {
                for x in (if inner { 0 } else { dx })..cols {
                    for part in 0..2 {
                        if !blocks.is_empty() {
                            let i = y * cols + x;
                            let a = blocks[i];
                            if inner && a.split & (if vertical { 2 } else { 1 }) == 0 {
                                continue;
                            }
                            let b = if inner { a } else { blocks[i - dy * cols - dx] };
                            let low = part * (1 + dx);
                            let high = low + 1 + dy;
                            let (u, v) = if inner { (high, low) } else { (low, high) };
                            if (inner || !all)
                                && (a.vector, a.same) == (b.vector, b.same)
                                && a.coded & (1 << u) == 0
                                && b.coded & (1 << v) == 0
                            {
                                continue;
                            }
                        }
                        let base =
                            8 * (y * line + x) + 4 * (part * along + usize::from(inner) * across);
                        smooth_group(p, base, across, along, q)
                    }
                }
            }
        }
    }
}
fn smooth_group(p: &mut [u8], base: usize, across: usize, along: usize, q: usize) {
    if smooth(p, base + 2 * along, across, q as i32) {
        for i in [0, 1, 3] {
            smooth(p, base + i * along, across, q as i32);
        }
    }
}
// Figures 153 to 156 for interlaced frames. Horizontal edges join samples two
// lines apart. A field transform has no such edge inside a macroblock.
fn filter_fields(
    p: &mut [u8],
    w: usize,
    q: usize,
    fields: &[bool],
    splits: &[[u8; 6]],
    plane: usize,
    rows: std::ops::Range<usize>,
) {
    let mb = if plane == 0 { 16 } else { 8 };
    let shape = |x: usize, y: usize, parity: usize| {
        let k = y / mb * (w / mb) + x / mb;
        let field = plane == 0 && fields[k];
        let block = if plane > 0 {
            3 + plane
        } else {
            x / 8 % 2 + 2 * if field { parity } else { y / 8 % 2 }
        };
        (field, splits[k][block])
    };
    for y in (rows.start + 8..=rows.end.saturating_sub(8)).step_by(4) {
        for x in (0..w).step_by(4) {
            for parity in 0..2 {
                let (field, shape) = shape(x, y, parity);
                let step = if field { 16 } else { 8 };
                if y % step == 0 || (y % step == step / 2 && shape & 1 != 0) {
                    smooth_group(p, (y + parity) * w + x, 2 * w, 1, q)
                }
            }
        }
    }
    for x in (4..w).step_by(4) {
        for y in rows.clone().step_by(8) {
            for parity in 0..2 {
                if x % 8 == 0 || shape(x, y, parity).1 & 2 != 0 {
                    smooth_group(p, (y + parity) * w + x, 1, 2 * w, q)
                }
            }
        }
    }
}
/// Sequence and entry point parameters.
#[derive(Clone, Copy, Default, PartialEq)]
struct Sequence {
    advanced: bool,
    w: usize,
    h: usize,
    largest: [usize; 2],
    post: bool,
    pulldown: bool,
    interlace: bool,
    counter: bool,
    segmented: bool,
    /// Leaky buckets, which entry points describe again.
    buckets: usize,
    fps: f64,
    pan: bool,
    refdist: bool,
    filter: bool,
    fast_uv: bool,
    extended: bool,
    extended_dmv: bool,
    dquant: usize,
    variable: bool,
    overlap: bool,
    quantizer: usize,
    interp: bool,
    /// Scales in eighths for luma and chroma of the output.
    maps: [Option<i32>; 2],
    // Main profile only.
    bframes: bool,
    range: bool,
    multires: bool,
    x8: bool,
}
impl Sequence {
    fn wmv3(header: &[u8]) -> Option<Self> {
        let mut b = Bits::new(header);
        // Pictures with other chroma formats, sprites and those of beta
        // encoders with a different transform are not VC-1.
        if b.get(2)? > 1 || b.get(2)? != 0 {
            return None;
        }
        b.skip(8)?;
        let mut s = Self {
            filter: b.flag()?,
            x8: b.flag()?,
            multires: b.flag()?,
            ..Default::default()
        };
        if !b.flag()? {
            return None;
        }
        s.fast_uv = b.flag()?;
        s.extended = b.flag()?;
        s.dquant = b.get(2)?;
        s.variable = b.flag()?;
        if b.flag()? {
            return None;
        }
        s.overlap = b.flag()?;
        b.skip(1)?;
        s.range = b.flag()?;
        s.bframes = b.get(3)? != 0;
        s.quantizer = b.get(2)?;
        s.interp = b.flag()?;
        Some(s)
    }
    fn header(data: &[u8]) -> Option<Self> {
        let mut b = Bits::new(data);
        if b.get(2)? != 3 {
            return None;
        }
        b.skip(3)?;
        if b.get(2)? != 1 {
            return None;
        }
        b.skip(8)?;
        let mut s = Self {
            advanced: true,
            post: b.flag()?,
            ..Default::default()
        };
        s.largest = [2 + 2 * b.get(12)?, 2 + 2 * b.get(12)?];
        s.pulldown = b.flag()?;
        s.interlace = b.flag()?;
        s.counter = b.flag()?;
        s.interp = b.flag()?;
        b.skip(1)?;
        s.segmented = b.flag()?;
        if b.flag()? {
            b.skip(28)?;
            if b.flag()? && b.get(4)? == 15 {
                b.skip(16)?
            }
            if b.flag()? {
                if b.flag()? {
                    s.fps = (b.get(16)? + 1) as f64 / 32.
                } else {
                    let n = [0, 24000, 25000, 30000, 50000, 60000, 48000, 72000];
                    let n = n.get(b.get(8)?).copied().unwrap_or(0);
                    let d = if b.get(4)? == 2 { 1001. } else { 1000. };
                    s.fps = n as f64 / d
                }
            }
            if b.flag()? {
                b.skip(24)?
            }
        }
        if b.flag()? {
            s.buckets = b.get(5)?;
            b.skip(8 + 32 * s.buckets)?
        }
        Some(s)
    }
    fn entry(&mut self, data: &[u8]) -> Option<()> {
        let mut b = Bits::new(data);
        b.skip(2)?;
        self.pan = b.flag()?;
        self.refdist = b.flag()?;
        self.filter = b.flag()?;
        self.fast_uv = b.flag()?;
        self.extended = b.flag()?;
        self.dquant = b.get(2)?;
        self.variable = b.flag()?;
        self.overlap = b.flag()?;
        self.quantizer = b.get(2)?;
        b.skip(8 * self.buckets)?;
        [self.w, self.h] = if b.flag()? {
            [2 + 2 * b.get(12)?, 2 + 2 * b.get(12)?]
        } else {
            self.largest
        };
        self.extended_dmv = self.extended && b.flag()?;
        for map in &mut self.maps {
            *map = if b.flag()? {
                Some(b.get(3)? as i32 + 9)
            } else {
                None
            }
        }
        Some(())
    }
}
/// A decoded picture and the motion that direct prediction refers to.
#[derive(Clone, Default)]
struct Frame {
    w: usize,
    h: usize,
    planes: [Vec<u8>; 3],
    strides: [usize; 3],
    /// What to show, where later changes to the samples only matter for
    /// prediction.
    shown: Option<[Vec<u8>; 3]>,
    interlaced: bool,
    reduced: bool,
    /// Vectors of the two fields of every macroblock.
    motion: Vec<[Vector; 2]>,
    /// For field pairs, vectors by parity and whether each refers to a
    /// field of the same parity.
    fields: [Vec<(Vector, bool)>; 2],
}
const I: usize = 1;
const P: usize = 2;
const B: usize = 3;
const BI: usize = 4;
#[derive(Clone, Default)]
struct Params {
    kind: usize,
    interlaced: bool,
    /// The types of both fields.
    pair: Option<[usize; 2]>,
    second: bool,
    bottom: bool,
    top_first: bool,
    skipped: bool,
    rounding: bool,
    reduced: bool,
    /// Halved width and height.
    small: [bool; 2],
    fraction: i32,
    distances: [usize; 2],
    q: usize,
    index: usize,
    half: bool,
    uniform: bool,
    quant: Option<QuantMap>,
    range: usize,
    extend: usize,
    cubic: bool,
    halfpel: bool,
    /// Macroblocks may have four vectors.
    mixed: bool,
    /// Two reference fields, or else the only one has the same parity.
    two: bool,
    same: bool,
    /// Field transform, forward or direct, or four vector flags.
    kinds: Option<Vec<bool>>,
    skips: Option<Vec<bool>>,
    ac: Option<Vec<bool>>,
    smooth: Option<Vec<bool>>,
    overlap: bool,
    selective: bool,
    modes: usize,
    vectors: usize,
    pattern: usize,
    twos: usize,
    fours: usize,
    fixed: Option<usize>,
    luma: usize,
    chroma: usize,
    dc: usize,
}
impl Params {
    fn field(&self) -> bool {
        self.pair.is_some()
    }
    fn quantizer(&mut self, s: &Sequence, b: &mut Bits) -> Option<()> {
        self.index = b.get(5)?;
        if self.index == 0 {
            return None;
        }
        self.half = self.index <= 8 && b.flag()?;
        self.uniform = match s.quantizer {
            0 => self.index <= 8,
            1 => b.flag()?,
            2 => false,
            _ => true,
        };
        self.q = if s.quantizer == 0 {
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
                21, 22, 23, 24, 25, 27, 29, 31,
            ][self.index]
        } else {
            self.index
        };
        Some(())
    }
    // Returns whether the picture turns out to be independent.
    fn fraction(&mut self, b: &mut Bits) -> Option<bool> {
        let code = b.get(3)?;
        let code = if code == 7 { 7 + b.get(4)? } else { code };
        if code == 22 {
            return Some(true);
        }
        self.fraction = *B_SCALE.get(code)?;
        Some(false)
    }
    fn transform(&mut self, s: &Sequence, b: &mut Bits) -> Option<()> {
        self.quant = Some(QuantMap::read(b, s.dquant, self.q)?);
        self.fixed = if !s.variable {
            Some(0)
        } else if b.flag()? {
            Some(b.get(2)?)
        } else {
            None
        };
        Some(())
    }
    // Motion modes of progressive pictures and fields, and any changes of
    // the light: a mask of fields with a scale and an offset each.
    fn mode(&mut self, b: &mut Bits) -> Option<[Option<(i32, i32)>; 2]> {
        let bidir = self.kind == B;
        let mut mode = unary(b, false, if bidir { 3 } else { 4 })?;
        let mut light = [None; 2];
        if bidir {
            mode += usize::from(mode == 3)
        } else if mode == 3 {
            mode = unary(b, false, 3)?;
            mode += usize::from(mode == 3);
            // Both, the top or the bottom field.
            let which = if !self.field() || b.flag()? {
                3
            } else {
                1 << b.get(1)?
            };
            for (i, v) in light.iter_mut().enumerate() {
                if which >> i & 1 != 0 && (i == 0 || self.field()) {
                    *v = Some(intensity(b)?)
                }
            }
        }
        let low = self.q <= 12;
        self.mixed = mode == if low { 1 } else { 4 };
        let bilinear = mode == if low { 4 } else { 0 };
        self.cubic = !bilinear;
        self.halfpel = bilinear || mode == 2;
        Some(light)
    }
}
fn intensity(b: &mut Bits) -> Option<(i32, i32)> {
    let scale = b.get(6)? as i32;
    let shift = b.get(6)? as i32;
    Some((scale, if shift >= 32 { shift - 64 } else { shift }))
}
const B_SCALE: [i32; 21] = [
    128, 85, 170, 64, 192, 51, 102, 153, 204, 43, 215, 37, 74, 111, 148, 185, 222, 32, 96, 160, 224,
];
impl Frame {
    fn new(w: usize, h: usize, interlace: bool) -> Self {
        let cols = w.div_ceil(16);
        let rows = if interlace {
            2 * h.div_ceil(32)
        } else {
            h.div_ceil(16)
        };
        Self {
            w,
            h,
            planes: [256, 64, 64].map(|n| vec![128; cols * rows * n]),
            strides: [16 * cols, 8 * cols, 8 * cols],
            motion: vec![Default::default(); cols * rows],
            ..Default::default()
        }
    }
    // Change the light of all lines or of one field.
    fn relight(&mut self, parity: Option<usize>, (scale, shift): (i32, i32)) {
        if self.shown.is_none() {
            self.shown = Some(self.planes.clone())
        }
        let (gain, bias) = if scale == 0 {
            (-64, 255 - 2 * shift)
        } else {
            (scale + 32, shift)
        };
        let mut maps = [[0u8; 256]; 2];
        for v in 0..256 {
            let i = v as i32;
            maps[0][v] = (((gain * i + 32) >> 6) + bias).clamp(0, 255) as u8;
            maps[1][v] = (((gain * (i - 128) + 32) >> 6) + 128).clamp(0, 255) as u8;
        }
        for (i, plane) in self.planes.iter_mut().enumerate() {
            let map = &maps[i.min(1)];
            let step = if parity.is_some() { 2 } else { 1 };
            for line in plane
                .chunks_exact_mut(self.strides[i])
                .skip(parity.unwrap_or(0))
                .step_by(step)
            {
                for v in line {
                    *v = map[*v as usize]
                }
            }
        }
    }
    // Match the sample range of a picture that refers to this one.
    fn rescale(&mut self, reduced: bool) {
        if self.reduced == reduced {
            return;
        }
        if self.shown.is_none() {
            self.shown = Some(self.visible())
        }
        self.reduced = reduced;
        for v in self.planes.iter_mut().flatten() {
            *v = if reduced {
                (((*v as i32 - 128) >> 1) + 128) as u8
            } else {
                expand(*v)
            }
        }
    }
    fn visible(&self) -> [Vec<u8>; 3] {
        let mut planes = self.planes.clone();
        if self.reduced {
            planes.iter_mut().flatten().for_each(|v| *v = expand(*v))
        }
        planes
    }
}
fn expand(v: u8) -> u8 {
    (2 * v as i32 - 128).clamp(0, 255) as u8
}
/// Decodes one picture after the other.
#[derive(Clone, Default)]
pub(crate) struct Decoder {
    s: Sequence,
    ready: bool,
    /// The older and the newer reference.
    refs: [Option<Arc<Frame>>; 2],
    last: Option<Arc<Frame>>,
    rounding: bool,
    refdist: usize,
    small: [bool; 2],
    /// Macroblocks which had to be concealed.
    pub(crate) concealed: usize,
}
/// Units of a packet with their type. A packet may lack the start code
/// of the frame in front.
fn units(data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let next =
        |from: usize| (from..data.len().saturating_sub(3)).find(|&i| data[i..i + 3] == [0, 0, 1]);
    let mut out = vec![];
    let mut add = |kind, data: &[u8]| {
        let mut unit = Vec::with_capacity(data.len());
        let mut zeros = 0;
        for (i, &v) in data.iter().enumerate() {
            if zeros >= 2 && v == 3 && data.get(i + 1).is_none_or(|&n| n <= 3) {
                zeros = 0;
                continue;
            }
            zeros = if v == 0 { zeros + 1 } else { 0 };
            unit.push(v)
        }
        out.push((kind, unit))
    };
    let mut at = next(0);
    let lead = &data[..at.unwrap_or(data.len())];
    if lead.iter().any(|&v| v != 0) {
        add(13, lead)
    }
    while let Some(p) = at {
        at = next(p + 3);
        add(
            data[p + 3],
            &data[p + 4..at.unwrap_or(data.len()).max(p + 4)],
        )
    }
    out
}
impl Decoder {
    /// Set up from the private data of a container: the four byte header of
    /// Simple and Main profile, which do not store the size of the picture,
    /// or the sequence header and entry point of Advanced profile.
    pub(crate) fn new(private: &[u8], w: usize, h: usize) -> Option<Self> {
        let mut d = Self::default();
        if private.windows(4).any(|v| v == [0, 0, 1, 15]) {
            let start = private.windows(3).position(|v| v == [0, 0, 1])?;
            for (kind, data) in units(&private[start..]) {
                d.header(kind, &data)?
            }
        } else {
            d.s = Sequence::wmv3(private)?;
            [d.s.w, d.s.h] = [w, h];
            d.ready = true
        }
        d.usable().then_some(d)
    }
    fn usable(&self) -> bool {
        self.ready && (1..=8192).contains(&self.s.w) && (1..=8192).contains(&self.s.h)
    }
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.s.w, self.s.h)
    }
    /// Zero where the stream does not say.
    pub(crate) fn fps(&self) -> f64 {
        self.s.fps
    }
    fn header(&mut self, kind: u8, data: &[u8]) -> Option<()> {
        match kind {
            15 => {
                let s = Sequence::header(data)?;
                self.ready &= s.largest == self.s.largest;
                self.s = Sequence {
                    w: self.s.w,
                    h: self.s.h,
                    ..s
                };
            }
            14 if self.s.advanced => {
                let old = [self.s.w, self.s.h];
                self.s.entry(data)?;
                self.ready = true;
                if old != [self.s.w, self.s.h] {
                    self.reset()
                }
            }
            _ => (),
        }
        Some(())
    }
    /// Forget all pictures but not the parameters.
    pub(crate) fn reset(&mut self) {
        self.refs = Default::default();
        self.last = None;
        self.refdist = 0;
    }
    /// 1 for intra, 2 for predicted and 3 for other pictures, which are never
    /// used as references. None for a packet which repeats a picture.
    pub(crate) fn kind(&self, data: &[u8]) -> Option<usize> {
        if !self.s.advanced {
            let mut b = Bits::new(data);
            b.skip(2 + usize::from(self.s.interp) + usize::from(self.s.range))?;
            return Some(if b.flag()? {
                2
            } else if !self.s.bframes || b.flag()? {
                1
            } else {
                3
            });
        }
        let at = data.windows(4).position(|v| v == [0, 0, 1, 13]);
        let mut b = Bits::new(&data[at.map_or(0, |i| i + 4)..]);
        // The sequence header may still follow in the same packet.
        let interlace = if let Some(p) = data.windows(4).position(|v| v == [0, 0, 1, 15]) {
            data.get(p + 9)? & 64 != 0
        } else {
            self.s.interlace
        };
        if interlace && b.flag()? && b.flag()? {
            return Some([1, 1, 2, 2, 3, 3, 3, 3][b.get(3)?]);
        }
        Some([2, 3, 1, 3, 2][unary(&mut b, true, 4)?])
    }
    fn simple_header(&mut self, b: &mut Bits) -> Option<(Params, [Option<(i32, i32)>; 2])> {
        let s = self.s;
        b.skip(2 + usize::from(s.interp))?;
        let mut p = Params {
            reduced: s.range && b.flag()?,
            ..Default::default()
        };
        p.kind = if b.flag()? {
            P
        } else if !s.bframes || b.flag()? {
            I
        } else if p.fraction(b)? {
            BI
        } else {
            B
        };
        if matches!(p.kind, I | BI) {
            b.skip(7)?
        }
        // Rounding alternates between predicted pictures.
        match p.kind {
            I | BI => self.rounding = true,
            P => self.rounding = !self.rounding,
            _ => (),
        }
        p.rounding = self.rounding;
        p.quantizer(&s, b)?;
        if s.extended {
            p.range = unary(b, true, 3)?
        }
        if s.multires && p.kind != B {
            let v = b.get(2)?;
            p.small = [v & 1 != 0, v & 2 != 0]
        } else {
            p.small = self.small
        }
        if s.x8 && matches!(p.kind, I | BI) && b.flag()? {
            return None;
        }
        let mut light = [None; 2];
        let size = self.blocks(&p);
        if matches!(p.kind, P | B) {
            light = self.progressive(&mut p, b, size)?
        }
        p.books(b)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        Some((p, light))
    }
    // The size of a picture or field in macroblocks.
    fn blocks(&self, p: &Params) -> (usize, usize) {
        let w = self.s.w.div_ceil(if p.small[0] { 32 } else { 16 });
        let h = self
            .s
            .h
            .div_ceil(if p.small[1] || p.field() { 32 } else { 16 });
        (w, h)
    }
    fn progressive(
        &self,
        p: &mut Params,
        b: &mut Bits,
        (mw, mh): (usize, usize),
    ) -> Option<[Option<(i32, i32)>; 2]> {
        let mut light = [None; 2];
        if p.kind == B {
            p.cubic = b.flag()?;
            p.halfpel = !p.cubic;
            p.kinds = bitplane(b, mw, mh)?;
        } else {
            light = p.mode(b)?;
            if p.mixed {
                p.kinds = bitplane(b, mw, mh)?
            }
        }
        p.skips = bitplane(b, mw, mh)?;
        p.vectors = b.get(2)?;
        p.pattern = b.get(2)?;
        p.transform(&self.s, b)?;
        Some(light)
    }
    fn advanced_header(&mut self, b: &mut Bits) -> Option<Params> {
        let s = self.s;
        let coding = if s.interlace { table(b)? } else { 0 };
        let mut p = Params {
            interlaced: coding == 1,
            ..Default::default()
        };
        if coding == 2 {
            let v = b.get(3)?;
            let kinds = if v < 4 { [I, P] } else { [B, BI] };
            let pair = [kinds[v >> 1 & 1], kinds[v & 1]];
            p.pair = Some(pair);
            p.kind = pair[0]
        } else {
            p.kind = [P, B, I, BI, P][unary(b, true, 4).inspect(|&n| p.skipped = n == 4)?]
        }
        if s.counter {
            b.skip(8)?
        }
        p.top_first = true;
        let mut windows = 1;
        if s.pulldown {
            if !s.interlace || s.segmented {
                windows += b.get(2)?
            } else {
                p.top_first = b.flag()?;
                windows += 1 + b.get(1)?
            }
        } else if s.interlace && !s.segmented {
            windows = 2
        }
        if s.pan && b.flag()? {
            b.skip(64 * windows)?
        }
        if p.skipped {
            return Some(p);
        }
        p.rounding = b.flag()?;
        b.skip(usize::from(s.interlace))?;
        if p.field() {
            p.bottom = !p.top_first;
            if matches!(p.kind, B | BI) {
                p.fraction(b)?;
                let near = self.refdist * p.fraction as usize >> 8;
                p.distances = [near, self.refdist.saturating_sub(near + 1)]
            } else {
                self.refdist = 0;
                if s.refdist {
                    self.refdist = b.get(2)?;
                    if self.refdist == 3 {
                        self.refdist += unary(b, true, 14)?
                    }
                }
                p.distances = [self.refdist; 2]
            }
        } else if !p.interlaced {
            b.skip(usize::from(s.interp))?;
            if p.kind == B && p.fraction(b)? {
                p.kind = BI
            }
        }
        Some(p)
    }
    // The part of the header that every field has.
    fn common(&self, p: &mut Params, b: &mut Bits) -> Option<[Option<(i32, i32)>; 2]> {
        let s = &self.s;
        let (mw, mh) = self.blocks(p);
        let mut light = [None; 2];
        p.quantizer(s, b)?;
        if s.post {
            b.skip(2)?
        }
        if matches!(p.kind, I | BI) {
            if p.interlaced {
                p.kinds = bitplane(b, mw, mh)?
            }
            // Raw flags for the macroblocks are None.
            p.ac = bitplane(b, mw, mh)?;
            p.overlap = s.overlap && p.q >= 9 && p.kind != B;
            if s.overlap && p.q <= 8 {
                let n = table(b)?;
                p.overlap = n > 0;
                if n == 2 {
                    p.selective = true;
                    p.smooth = bitplane(b, mw, mh)?
                }
            }
            p.books(b)?;
            p.quant = Some(QuantMap::read(b, s.dquant, p.q)?);
            return Some(light);
        }
        if p.interlaced && p.kind == B && p.fraction(b)? {
            return None;
        }
        if p.field() && p.kind == P {
            p.two = b.flag()?;
            p.same = !p.two && b.flag()?
        }
        if s.extended {
            p.range = unary(b, true, 3)?
        }
        if s.extended_dmv && (p.interlaced || p.field()) {
            p.extend = unary(b, true, 3)?
        }
        if p.interlaced {
            p.cubic = true;
            p.mixed = p.kind == P && b.flag()?;
            if b.flag()? {
                light = [Some(intensity(b)?), None]
            }
            if p.kind == B {
                p.kinds = bitplane(b, mw, mh)?
            }
            p.skips = bitplane(b, mw, mh)?;
            p.modes = b.get(2)?;
            p.vectors = b.get(2)?;
            p.pattern = b.get(3)?;
            p.twos = b.get(2)?;
            if p.mixed || p.kind == B {
                p.fours = b.get(2)?
            }
            p.transform(s, b)?
        } else if p.field() {
            light = p.mode(b)?;
            if p.kind == B {
                p.two = true;
                p.kinds = bitplane(b, mw, mh)?
            }
            p.modes = b.get(3)?;
            p.vectors = b.get(2 + usize::from(p.two))?;
            p.pattern = b.get(3)?;
            if p.mixed {
                p.fours = b.get(2)?
            }
            p.transform(s, b)?
        } else {
            light = self.progressive(p, b, (mw, mh))?
        }
        p.books(b)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        Some(light)
    }
    /// Decode one picture without showing it.
    fn decode(&mut self, data: &[u8]) -> Option<()> {
        if !self.s.advanced {
            if data.is_empty() {
                return self.last.as_ref().map(|_| ());
            }
            let mut b = Bits::new(data);
            let (p, light) = self.simple_header(&mut b)?;
            if self.small != p.small && p.kind == P {
                return None;
            }
            self.small = p.small;
            let w = self.s.w.div_ceil(1 + usize::from(p.small[0]));
            let h = self.s.h.div_ceil(1 + usize::from(p.small[1]));
            let mut frame = Frame::new(w, h, false);
            frame.reduced = p.reduced;
            self.picture(&p, light, &mut frame, None, vec![(0, b)])?;
            self.store(p.kind, frame);
            return Some(());
        }
        let mut units = units(data).into_iter().peekable();
        while let Some((kind, unit)) = units.next_if(|u| u.0 != 13) {
            self.header(kind, &unit)?
        }
        if !self.usable() {
            return None;
        }
        let unit = units.next()?.1;
        let mut b = Bits::new(&unit);
        let mut p = self.advanced_header(&mut b)?;
        if p.skipped {
            let last = self.refs[1].clone()?;
            let mut copy = Frame::clone(&last);
            copy.planes = last.shown.clone().unwrap_or_else(|| last.planes.clone());
            copy.shown = None;
            copy.motion.fill(Default::default());
            copy.fields = Default::default();
            self.store(P, copy);
            return Some(());
        }
        let mut light = self.common(&mut p, &mut b)?;
        let rest: Vec<_> = units.collect();
        let mut frame = Frame::new(self.s.w, self.s.h, self.s.interlace);
        frame.interlaced = p.interlaced || p.field();
        let split = rest.iter().position(|u| u.0 == 12).unwrap_or(rest.len());
        let reference = p.kind;
        let mh = self.blocks(&p).1;
        let mut first = None;
        for (i, part) in [&rest[..split], &rest[split..]].into_iter().enumerate() {
            if i == 1 {
                let Some(pair) = p.pair else { break };
                p = Params {
                    kind: pair[1],
                    pair: p.pair,
                    second: true,
                    bottom: !p.bottom,
                    top_first: p.top_first,
                    rounding: p.rounding,
                    fraction: p.fraction,
                    distances: p.distances,
                    ..Default::default()
                };
                let Some((_, unit)) = part.first() else {
                    // Show the other field twice.
                    let own = usize::from(p.bottom);
                    for (plane, &n) in frame.planes.iter_mut().zip(&frame.strides) {
                        for pair in plane.chunks_exact_mut(2 * n) {
                            let (a, b) = pair.split_at_mut(n);
                            if own == 0 {
                                a.copy_from_slice(b)
                            } else {
                                b.copy_from_slice(a)
                            }
                        }
                    }
                    self.concealed += 1;
                    break;
                };
                b = Bits::new(unit);
                light = self.common(&mut p, &mut b)?;
                first = Some(frame.clone());
            }
            let mut slices = vec![(0, b.clone())];
            for (_, unit) in part.iter().filter(|u| u.0 == 11) {
                let mut b = Bits::new(unit);
                let row = b.get(9)? % mh;
                if b.flag()? {
                    // The headers of slices repeat that of the picture.
                    let mut copy = self.clone();
                    if !p.second {
                        copy.advanced_header(&mut b)?;
                    }
                    let mut q = Params {
                        kind: p.kind,
                        interlaced: p.interlaced,
                        pair: p.pair,
                        ..Default::default()
                    };
                    self.common(&mut q, &mut b)?;
                }
                if row > slices.last()?.0 {
                    slices.push((row, b))
                }
            }
            self.picture(&p, light, &mut frame, first.as_mut(), slices)?;
        }
        if let Some(first) = first
            && first.shown.is_some()
        {
            // The changed light of the first field stays for prediction.
            let own = usize::from(!p.bottom);
            frame.shown = Some(frame.planes.clone());
            for (i, plane) in frame.planes.iter_mut().enumerate() {
                let n = frame.strides[i];
                for (a, b) in plane
                    .chunks_exact_mut(n)
                    .zip(first.planes[i].chunks_exact(n))
                    .skip(own)
                    .step_by(2)
                {
                    a.copy_from_slice(b)
                }
            }
        }
        self.store(reference, frame);
        Some(())
    }
    fn store(&mut self, kind: usize, frame: Frame) {
        let frame = Arc::new(frame);
        if matches!(kind, I | P) {
            self.refs.swap(0, 1);
            self.refs[1] = Some(frame.clone())
        }
        self.last = Some(frame)
    }
    // Decode a frame or one field. `first` is the field decoded before.
    fn picture(
        &mut self,
        p: &Params,
        light: [Option<(i32, i32)>; 2],
        frame: &mut Frame,
        mut first: Option<&mut Frame>,
        slices: Vec<(usize, Bits)>,
    ) -> Option<()> {
        if matches!(p.kind, P | B) {
            for (i, old) in self.refs.iter_mut().enumerate() {
                if p.kind == P && (i == 0 || old.is_none() && p.second) {
                    continue;
                }
                let old = old.as_mut()?;
                if (old.w, old.h) != (frame.w, frame.h) {
                    return None;
                }
                if old.reduced != p.reduced {
                    Arc::make_mut(old).rescale(p.reduced)
                }
            }
        }
        for (parity, change) in light.into_iter().enumerate() {
            let Some(change) = change else { continue };
            if p.second
                && parity != usize::from(p.bottom)
                && let Some(first) = first.as_deref_mut()
            {
                first.relight(Some(parity), change)
            } else if let Some(old) = &mut self.refs[1] {
                Arc::make_mut(old).relight(p.field().then_some(parity), change)
            }
        }
        let refs = if p.kind == B {
            [self.refs[0].as_deref(), self.refs[1].as_deref()]
        } else {
            [self.refs[1].as_deref(), None]
        };
        let (mw, mh) = self.blocks(p);
        let own = usize::from(p.bottom);
        let mut w = Work {
            s: &self.s,
            p,
            quant: p.quant.unwrap_or(QuantMap::Fixed),
            mw,
            mh,
            top: 0,
            refs,
            pair: first.as_deref(),
            wide: Default::default(),
            cells: [4, 1, 1].map(|n| vec![Cell::default(); n * mw * mh]),
            coded: vec![false; 4 * mw * mh],
            mv: std::array::from_fn(|_| vec![[0; 2]; 4 * mw * mh]),
            same: std::array::from_fn(|_| vec![None; 4 * mw * mh]),
            intra: vec![0; mw * mh],
            paired: vec![false; mw * mh],
            fields: vec![false; mw * mh],
            splits: vec![[0; 6]; if p.interlaced { mw * mh } else { 0 }],
            edges: [4, 1, 1].map(|n| vec![Edge::default(); n * mw * mh]),
            motion: vec![Default::default(); mw * mh],
            escape: [0; 2],
            shape: None,
            whole: None,
            offset: if p.field() { own } else { 0 },
            step: if p.field() { 2 } else { 1 },
            frame,
        };
        if p.overlap {
            w.wide = w.frame.planes.each_ref().map(|v| vec![i16::MIN; v.len()])
        }
        let starts: Vec<_> = slices.iter().map(|s| s.0).collect();
        let ends = starts.iter().skip(1).copied().chain([mh]);
        let mut lost = 0;
        for ((start, mut b), end) in slices.into_iter().zip(ends) {
            w.top = start;
            w.escape = [0; 2];
            for k in start * mw..end * mw {
                if w.macroblock(&mut b, k).is_none() {
                    for k in k..end * mw {
                        w.conceal(k)
                    }
                    lost += end * mw - k;
                    break;
                }
            }
        }
        w.smooth(&starts);
        if self.s.filter {
            w.deblock(&starts)
        }
        let motion = std::mem::take(&mut w.motion);
        if p.field() {
            frame.fields[own] = (0..mw * mh)
                .map(|k| (motion[k][0], motion[k][1] == [0; 2]))
                .collect();
        } else {
            for (a, b) in frame.motion.iter_mut().zip(motion) {
                *a = b
            }
        }
        self.concealed += lost;
        Some(())
    }
    /// Show the result of the last packet once more.
    pub(crate) fn present(&self, m: &mut Media) -> Option<()> {
        let f = self.last.as_ref()?;
        self.show(m, f)
    }
    /// Show the newest reference.
    pub(crate) fn present_reference(&self, m: &mut Media) -> Option<()> {
        self.show(m, self.refs[1].as_ref()?)
    }
    fn show(&self, m: &mut Media, f: &Frame) -> Option<()> {
        let s = &self.s;
        // Containers may give a smaller visible size.
        if m.w > s.w || m.h > s.h {
            return None;
        }
        let full;
        let planes = if let Some(p) = &f.shown {
            p
        } else if f.reduced {
            full = f.visible();
            &full
        } else {
            &f.planes
        };
        let mut data = Vec::with_capacity(m.w * m.h * 3 / 2);
        for (i, plane) in planes.iter().enumerate() {
            let n = f.strides[i];
            let half = usize::from(i > 0);
            let (w, h) = ((m.w + half) >> half, (m.h + half) >> half);
            let start = data.len();
            if (f.w, f.h) == (s.w, s.h) {
                for row in plane.chunks_exact(n).take(h) {
                    data.extend_from_slice(&row[..w])
                }
            } else {
                // A picture coded at a reduced size.
                let rows = plane.len() / n;
                for y in 0..h {
                    let row = &plane[(y * f.h / s.h).min(rows - 1) * n..][..n];
                    data.extend((0..w).map(|x| row[(x * f.w / s.w).min(n - 1)]))
                }
            }
            if let Some(scale) = s.maps[half] {
                for v in &mut data[start..] {
                    *v = ((((*v as i32 - 128) * scale + 4) >> 3) + 128).clamp(0, 255) as u8
                }
            }
        }
        m.picture(&data, 8, Chroma::C420, m.signal)
    }
    /// Decode the picture of one packet, with any headers in front, and
    /// queue exactly this picture. Packets arrive in decoding order.
    pub(crate) fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let before = self.concealed;
        self.decode(data)?;
        m.recovered += u64::from(self.concealed > before);
        if m.w == 0 {
            let fps = if self.s.fps > 0. { self.s.fps } else { 25. };
            m.dimensions(self.s.w, self.s.h, fps)?
        }
        self.present(m)
    }
}
impl Params {
    fn books(&mut self, b: &mut Bits) -> Option<()> {
        let pick = |n| {
            if self.index <= 8 && n == 0 {
                113
            } else {
                96 + 2 * n
            }
        };
        let chroma = table(b)?;
        self.chroma = pick(chroma) + 1;
        self.luma = pick(chroma);
        if matches!(self.kind, I | BI) {
            self.luma = pick(table(b)?)
        }
        self.dc = 92 + 2 * b.get(1)?;
        Some(())
    }
}
/// What later intra blocks take from this one, before dequantization.
#[derive(Clone, Copy, Default)]
struct Cell {
    /// The quantizer, zero for other blocks.
    q: usize,
    dc: i32,
    /// The first column and the first row.
    edges: [[i32; 7]; 2],
}
/// What decides about the filtering of the edges of a block.
#[derive(Clone, Copy, Default)]
struct Edge {
    vector: [i16; 2],
    same: bool,
    coded: u8,
    split: u8,
}
/// Prediction of one macroblock with sixteen samples per line.
type Block = [[u8; 256]; 3];
struct View<'a> {
    data: &'a [u8],
    stride: usize,
    w: i32,
    h: i32,
    /// Lines beyond the border repeat those of the same field.
    paired: bool,
}
/// Pixels of a block: its first line and column, and line distance.
#[derive(Clone, Copy)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    step: usize,
}
struct Work<'a> {
    s: &'a Sequence,
    p: &'a Params,
    quant: QuantMap,
    mw: usize,
    mh: usize,
    /// First row of the slice.
    top: usize,
    refs: [Option<&'a Frame>; 2],
    pair: Option<&'a Frame>,
    /// Intra samples before smoothing, less 128.
    wide: [Vec<i16>; 3],
    cells: [Vec<Cell>; 3],
    coded: Vec<bool>,
    // Four entries for each macroblock, by direction.
    mv: [Vec<Vector>; 2],
    same: [Vec<Option<bool>>; 2],
    /// Intra blocks as a mask.
    intra: Vec<u8>,
    /// Macroblocks with separate vectors for both fields.
    paired: Vec<bool>,
    /// Macroblocks with a field transform.
    fields: Vec<bool>,
    splits: Vec<[u8; 6]>,
    edges: [Vec<Edge>; 3],
    motion: Vec<[Vector; 2]>,
    /// Bits of escaped levels and runs.
    escape: [usize; 2],
    /// Transform of the first block, which may choose it for all.
    shape: Option<(usize, bool)>,
    whole: Option<usize>,
    offset: usize,
    step: usize,
    frame: &'a mut Frame,
}
fn dc_step(q: usize) -> i32 {
    (match q {
        1 | 2 => 2 * q,
        3 | 4 => 8,
        _ => q / 2 + 6,
    }) as i32
}
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.clamp(b.min(c), b.max(c))
}
fn halve(v: i32) -> i32 {
    (v + i32::from(v & 3 == 3)) >> 1
}
fn wrap(v: i32, limit: i32) -> i32 {
    (v + limit).rem_euclid(2 * limit) - limit
}
impl View<'_> {
    // Quarter sample interpolation, section 8.3.6.5. Half of the bits of
    // a result in both directions are dropped after the vertical filter.
    fn fetch(
        &self,
        (x, y): (i32, i32),
        v: Vector,
        area: Area,
        (cubic, round): (bool, bool),
        out: &mut [u8],
        average: bool,
    ) {
        let (fx, fy) = ((v[0] & 3) as usize, (v[1] & 3) as usize);
        let (x, y) = (x + (v[0] >> 2), y + (v[1] >> 2));
        let (w, h) = (area.w, area.h);
        // One sample before and two after.
        let mut copy = [0u8; 19 * 19];
        let inside = x >= 1 && y >= 1 && x + w as i32 + 2 <= self.w && y + h as i32 + 2 <= self.h;
        let (data, stride) = if inside {
            (
                &self.data[(y - 1) as usize * self.stride + x as usize - 1..],
                self.stride,
            )
        } else {
            for (j, row) in copy.chunks_exact_mut(19).take(h + 3).enumerate() {
                let line = y + j as i32 - 1;
                let line = if self.paired && self.h >= 2 {
                    let parity = line & 1;
                    line.clamp(parity, self.h - 1 - ((self.h - 1 - parity) & 1))
                } else {
                    line.clamp(0, self.h - 1)
                };
                let line = &self.data[line as usize * self.stride..];
                for (i, v) in row.iter_mut().take(w + 3).enumerate() {
                    *v = line[(x + i as i32 - 1).clamp(0, self.w - 1) as usize]
                }
            }
            (&copy[..], 19)
        };
        let r = i32::from(round);
        let at = |j: usize| &data[j * stride..][..w + 3];
        const TAPS: [[i32; 4]; 4] = [[0; 4], [-4, 53, 18, -3], [-1, 9, 9, -1], [-3, 18, 53, -4]];
        let mut line = [0u8; 16];
        for j in 0..h {
            let line = &mut line[..w];
            if fx == 0 && fy == 0 {
                line.copy_from_slice(&at(j + 1)[1..=w])
            } else if !cubic {
                let (a, b) = (at(j + 1), at(j + 2));
                let (fx, fy) = (fx as i32, fy as i32);
                for (i, v) in line.iter_mut().enumerate() {
                    let f = |p: &[u8]| p[i + 1] as i32 * (4 - fx) + p[i + 2] as i32 * fx;
                    *v = ((f(a) * (4 - fy) + f(b) * fy + 8 - r) >> 4) as u8
                }
            } else {
                let bits = |f| if f == 2 { 4 } else { 6 };
                let rows = [at(j), at(j + 1), at(j + 2), at(j + 3)];
                let t = TAPS[fy];
                let down = |i: usize| {
                    t[0] * rows[0][i] as i32
                        + t[1] * rows[1][i] as i32
                        + t[2] * rows[2][i] as i32
                        + t[3] * rows[3][i] as i32
                };
                if fx == 0 {
                    let n = bits(fy);
                    for (i, v) in line.iter_mut().enumerate() {
                        *v = ((down(i + 1) + (1 << (n - 1)) - 1 + r) >> n).clamp(0, 255) as u8
                    }
                } else {
                    let mut wide = [0i32; 19];
                    let mut n = bits(fx);
                    if fy == 0 {
                        for (a, &b) in wide.iter_mut().zip(rows[1]) {
                            *a = b as i32
                        }
                    } else {
                        let first = bits(fx) + bits(fy) - 7;
                        n = 7;
                        for (i, a) in wide[..w + 3].iter_mut().enumerate() {
                            *a = (down(i) + (1 << (first - 1)) - 1 + r) >> first
                        }
                    }
                    let t = TAPS[fx];
                    for (v, a) in line.iter_mut().zip(wide.windows(4)) {
                        let sum = t[0] * a[0] + t[1] * a[1] + t[2] * a[2] + t[3] * a[3];
                        *v = ((sum + (1 << (n - 1)) - r) >> n).clamp(0, 255) as u8
                    }
                }
            }
            let out = &mut out[(area.y + j * area.step) * 16 + area.x..][..w];
            if average {
                for (o, &v) in out.iter_mut().zip(&*line) {
                    *o = ((*o as u16 + v as u16 + 1) >> 1) as u8
                }
            } else {
                out.copy_from_slice(line)
            }
        }
    }
}
// One line of the inverse transform, tables 71 and 72 of section 8.1.3.11.
fn eight(x: [i32; 8], round: i32, shift: u32, lower: i32) -> [i32; 8] {
    let (a, b) = (12 * (x[0] + x[4]) + round, 12 * (x[0] - x[4]) + round);
    let (c, d) = (16 * x[2] + 6 * x[6], 6 * x[2] - 16 * x[6]);
    let even = [a + c, b + d, b - d, a - c];
    let odd = [
        16 * x[1] + 15 * x[3] + 9 * x[5] + 4 * x[7],
        15 * x[1] - 4 * x[3] - 16 * x[5] - 9 * x[7],
        9 * x[1] - 16 * x[3] + 4 * x[5] + 15 * x[7],
        4 * x[1] - 9 * x[3] + 15 * x[5] - 16 * x[7],
    ];
    let mut y = [0; 8];
    for i in 0..4 {
        y[i] = (even[i] + odd[i]) >> shift;
        y[7 - i] = (even[i] - odd[i] + lower) >> shift
    }
    y
}
fn four(x: [i32; 4], round: i32, shift: u32) -> [i32; 4] {
    let (a, b) = (17 * (x[0] + x[2]) + round, 17 * (x[0] - x[2]) + round);
    let (c, d) = (22 * x[1] + 10 * x[3], 10 * x[1] - 22 * x[3]);
    [a + c, b + d, b - d, a - c].map(|v| v >> shift)
}
// The coefficients of a `w` by `h` block are packed.
fn inverse(a: &mut [i32; 64], w: usize, h: usize) {
    for row in a.chunks_exact_mut(w).take(h) {
        if w == 8 {
            let y = eight(std::array::from_fn(|i| row[i]), 4, 3, 0);
            row.copy_from_slice(&y)
        } else {
            let y = four(std::array::from_fn(|i| row[i]), 4, 3);
            row.copy_from_slice(&y)
        }
    }
    for x in 0..w {
        if h == 8 {
            let y = eight(std::array::from_fn(|i| a[i * w + x]), 64, 7, 1);
            for (i, v) in y.into_iter().enumerate() {
                a[i * w + x] = v
            }
        } else {
            let y = four(std::array::from_fn(|i| a[i * w + x]), 64, 7);
            for (i, v) in y.into_iter().enumerate() {
                a[i * w + x] = v
            }
        }
    }
}
impl Work<'_> {
    fn flag(plane: &Option<Vec<bool>>, b: &mut Bits, k: usize) -> Option<bool> {
        match plane {
            Some(v) => v.get(k).copied(),
            None => b.flag(),
        }
    }
    fn quantizer(&self, b: &mut Bits, k: usize) -> Option<usize> {
        let (x, y) = (k % self.mw, k / self.mw);
        self.quant.block(b, self.p.q, x, y, self.mw, self.mh)
    }
    fn half(&self, q: usize) -> i32 {
        i32::from(self.p.half && q == self.p.q && !matches!(self.quant, QuantMap::Explicit))
    }
    // Run, level and whether a coefficient is the last, section 8.1.3.4.
    fn level(&mut self, b: &mut Bits, n: usize) -> Option<(bool, usize, i32)> {
        let mut v = book(b, n)?;
        let mode = if v != 0 { 3 } else { unary(b, false, 2)? };
        if mode == 2 {
            let last = b.flag()?;
            if self.escape[0] == 0 {
                let short =
                    self.p.q < 8 || !matches!(self.quant, QuantMap::Fixed | QuantMap::Implicit(_));
                self.escape[0] = if short {
                    match b.get(3)? {
                        0 => 8 + b.get(2)?,
                        n => n,
                    }
                } else {
                    2 + unary(b, false, 6)?
                };
                self.escape[1] = 3 + b.get(2)?;
            }
            let run = b.get(self.escape[1])?;
            let negative = b.flag()?;
            let level = b.get(self.escape[0])? as i32;
            return Some((last, run, if negative { -level } else { level }));
        }
        if mode < 2 {
            v = book(b, n)?;
            if v == 0 {
                return None;
            }
        }
        let run = (v >> 6 & 63) + if mode == 1 { v >> 20 } else { 0 };
        let level = (v & 63) + if mode == 0 { v >> 13 & 127 } else { 0 };
        let level = level as i32;
        Some((v & 4096 != 0, run, if b.flag()? { -level } else { level }))
    }
    // Where block `j` of a macroblock starts, and the distance of its lines.
    fn place(&self, k: usize, j: usize) -> (usize, usize, usize) {
        let (x, y) = (k % self.mw, k / self.mw);
        let plane = j.saturating_sub(3);
        let stride = self.frame.strides[plane];
        let line = stride * self.step;
        let base = self.offset * stride;
        if j >= 4 {
            (plane, base + 8 * y * line + 8 * x, line)
        } else if self.fields[k] {
            let first = 16 * y + j / 2;
            (0, base + first * line + 16 * x + 8 * (j & 1), 2 * line)
        } else {
            let first = 16 * y + 8 * (j / 2);
            (0, base + first * line + 16 * x + 8 * (j & 1), line)
        }
    }
    fn cell(&self, k: usize, j: usize) -> (usize, usize) {
        let (x, y) = (k % self.mw, k / self.mw);
        if j < 4 {
            (2 * x + j % 2, 2 * y + j / 2)
        } else {
            (x, y)
        }
    }
    // An intra block with DC and AC prediction from its neighbours.
    fn intra_block(
        &mut self,
        b: &mut Bits,
        k: usize,
        j: usize,
        q: usize,
        coded: bool,
        ac: bool,
    ) -> Option<()> {
        let p = self.p;
        let own = matches!(p.kind, I | BI);
        let plane = j.saturating_sub(3);
        let cols = if j < 4 { 2 * self.mw } else { self.mw };
        let (x, y) = self.cell(k, j);
        let at = y * cols + x;
        let first = if j < 4 { 2 * self.top } else { self.top };
        // Outside of the picture there is gray without smoothing.
        let outside = (own && !self.s.advanced).then(|| Cell {
            q,
            dc: if p.overlap {
                0
            } else {
                (1024 + dc_step(q) / 2) / dc_step(q)
            },
            ..Default::default()
        });
        let half = |n| self.half(n);
        let get = |on: bool, at: usize| {
            if !on {
                return outside;
            }
            let c = self.cells[plane][at];
            (c.q != 0).then(|| c.scaled(q, &half))
        };
        let left = get(x > 0, at.wrapping_sub(1));
        let up = get(y > first, at.wrapping_sub(cols));
        let diagonal = get(x > 0 && y > first, at.wrapping_sub(cols + 1)).map_or(0, |c| c.dc);
        let above = match (&left, &up) {
            (Some(l), Some(u)) => (l.dc - diagonal).abs() < (diagonal - u.dc).abs(),
            _ => up.is_some(),
        };
        let from = if above { up } else { left };
        let used = ac && from.is_some();
        let from = from.unwrap_or_default();
        let mut delta = book(b, p.dc + usize::from(j >= 4))?;
        if delta != 0 {
            let extra = 3usize.saturating_sub(q);
            delta = if delta == 119 {
                b.get(8 + extra)?
            } else {
                ((delta - 1) << extra) + 1 + b.get(extra)?
            };
        }
        let delta = delta as i32;
        let dc = from.dc
            + if delta != 0 && b.flag()? {
                -delta
            } else {
                delta
            };
        let mut a = [0i32; 64];
        if coded {
            let scan: &[usize; 64] =
                if p.interlaced && !used || !own && (p.field() || p.interlaced && !used) {
                    &INTER_SCAN
                } else if !own && !p.interlaced {
                    &INTER
                } else if own && !ac || !own && !used {
                    &SCAN
                } else if above {
                    &FROM_TOP
                } else {
                    &FROM_LEFT
                };
            let books = if j < 4 { p.luma } else { p.chroma };
            let mut i = 1;
            loop {
                let (last, run, v) = self.level(b, books)?;
                i += run;
                a[*scan.get(i)?] = v;
                i += 1;
                if last {
                    break;
                }
            }
        }
        let mut cell = Cell {
            q,
            dc,
            ..Default::default()
        };
        for i in 1..8 {
            if ac {
                a[if above { i } else { i * 8 }] += from.edges[usize::from(above)][i - 1]
            }
            cell.edges[0][i - 1] = a[i * 8];
            cell.edges[1][i - 1] = a[i];
        }
        self.cells[plane][at] = cell;
        let scale = 2 * q as i32 + self.half(q);
        let dead = if p.uniform { 0 } else { q as i32 };
        for v in &mut a[1..] {
            *v = (*v * scale + v.signum() * dead).clamp(-2048, 2047)
        }
        a[0] = (dc * dc_step(q)).clamp(-2048, 2047);
        inverse(&mut a, 8, 8);
        let (plane, start, line) = self.place(k, j);
        let wide = !self.wide[plane].is_empty();
        // Without advanced profile the level of gray is part of the DC,
        // unless the picture is smoothed.
        let gray = if own && !self.s.advanced && !p.overlap {
            0
        } else {
            128
        };
        for (i, row) in a.chunks_exact(8).enumerate() {
            let at = start + i * line;
            if wide {
                for (o, &v) in self.wide[plane][at..at + 8].iter_mut().zip(row) {
                    *o = v as i16
                }
            } else {
                for (o, &v) in self.frame.planes[plane][at..at + 8].iter_mut().zip(row) {
                    *o = (v + gray).clamp(0, 255) as u8
                }
            }
        }
        if let Some(e) = self.edges[plane].get_mut(at) {
            e.coded = 15
        }
        Some(())
    }
    fn intra_all(&mut self, b: &mut Bits, k: usize, q: usize, mask: usize, ac: bool) -> Option<()> {
        self.intra[k] = 63;
        for j in 0..6 {
            self.intra_block(b, k, j, q, mask & (32 >> j) != 0, ac)?
        }
        Some(())
    }
    // Read the transform of the first block, or of all.
    fn first_shape(&mut self, b: &mut Bits) -> Option<()> {
        self.shape = None;
        self.whole = None;
        if self.p.fixed.is_none() {
            let rate = usize::from(self.p.q >= 5) + usize::from(self.p.q >= 13);
            let code = CODES.first[rate].read(b)?;
            self.shape = Some((code % 8, code >= 8))
        }
        Some(())
    }
    // Residual of a predicted block, section 8.3.6.
    fn residual(&mut self, b: &mut Bits, k: usize, j: usize, q: usize) -> Option<()> {
        let p = self.p;
        let rate = usize::from(p.q >= 5) + usize::from(p.q >= 13);
        let (kind, part) = if let Some(kind) = p.fixed {
            (kind, 0)
        } else if let Some((code, all)) = self.shape {
            // Further blocks signal their coded part.
            self.shape = None;
            if all {
                self.whole = Some(SHAPE[code].0)
            }
            SHAPE[code]
        } else if let Some(kind) = self.whole {
            (kind, 0)
        } else {
            SHAPE[CODES.next[rate].read(b)?]
        };
        let order: &[usize] = if p.interlaced || p.field() {
            // Tables 242–245.
            match kind {
                0 => &INTER_SCAN,
                1 => &[
                    0, 8, 16, 24, 1, 9, 2, 17, 25, 10, 3, 18, 26, 4, 11, 19, 12, 5, 13, 20, 27, 6,
                    21, 28, 14, 22, 29, 7, 30, 15, 23, 31,
                ],
                2 => &[
                    0, 1, 2, 4, 8, 5, 12, 9, 6, 3, 16, 20, 24, 28, 13, 10, 17, 14, 21, 18, 25, 29,
                    7, 22, 11, 26, 15, 30, 19, 23, 27, 31,
                ],
                _ => &[0, 4, 8, 12, 1, 5, 9, 2, 13, 6, 10, 3, 14, 7, 11, 15],
            }
        } else {
            scan(kind, self.s.advanced)
        };
        let (tw, th) = [(8, 8), (8, 4), (4, 8), (4, 4)][kind];
        let parts = 64 / (tw * th);
        let present = match (kind, part) {
            (0, _) => 1,
            (3, _) => 1 + CODES.parts[rate].read(b)?,
            (_, 0) => [3, 1, 2][table(b)?],
            _ => part,
        };
        let (plane, start, line) = self.place(k, j);
        let scale = 2 * q as i32 + self.half(q);
        let dead = if p.uniform { 0 } else { q as i32 };
        let mut coded = 0;
        for sub in 0..parts {
            if present >> (parts - sub - 1) & 1 == 0 {
                continue;
            }
            let mut a = [0; 64];
            let mut i = 0;
            loop {
                let (last, run, v) = self.level(b, p.chroma)?;
                i += run;
                a[*order.get(i)?] = (v * scale + v.signum() * dead).clamp(-2048, 2047);
                i += 1;
                if last {
                    break;
                }
            }
            inverse(&mut a, tw, th);
            let (ox, oy) = (sub * tw % 8, sub * tw / 8 * th);
            for y in (oy..oy + th).step_by(4) {
                for x in (ox..ox + tw).step_by(4) {
                    coded |= 1 << (y / 4 * 2 + x / 4)
                }
            }
            for (y, row) in a.chunks_exact(tw).take(th).enumerate() {
                let at = start + (oy + y) * line + ox;
                for (o, &v) in self.frame.planes[plane][at..at + tw].iter_mut().zip(row) {
                    *o = (*o as i32 + v).clamp(0, 255) as u8
                }
            }
        }
        if p.interlaced {
            self.splits[k][j] = kind as u8
        }
        let (x, y) = self.cell(k, j);
        let cols = if j < 4 { 2 * self.mw } else { self.mw };
        let e = &mut self.edges[plane][y * cols + x];
        e.coded = coded;
        e.split = kind as u8;
        Some(())
    }
    fn view(&self, dir: usize, plane: usize, parity: Option<usize>) -> Option<View<'_>> {
        let p = self.p;
        let own = usize::from(p.bottom);
        let near = p.second && dir == 0 && parity == Some(1 - own);
        let f = if near { self.pair } else { self.refs[dir] }?;
        let stride = f.strides[plane];
        let data = &f.planes[plane][..];
        // Advanced profile extends the coded size, the others whole
        // macroblocks.
        let (w, h) = if self.s.advanced {
            let half = usize::from(plane > 0);
            ((f.w + half) >> half, (f.h + half) >> half)
        } else {
            (stride, data.len() / stride)
        };
        Some(match parity {
            Some(n) => View {
                data: &data[n * stride..],
                stride: 2 * stride,
                w: w as i32,
                h: ((h + 1 - n) / 2) as i32,
                paired: false,
            },
            None => View {
                data,
                stride,
                w: w as i32,
                h: h as i32,
                paired: f.interlaced,
            },
        })
    }
    // Predict one plane of a part of a macroblock.
    fn predict(
        &self,
        dir: usize,
        plane: usize,
        k: usize,
        mut v: Vector,
        parity: Option<usize>,
        area: Area,
        out: &mut Block,
        average: bool,
    ) -> Option<()> {
        let size = if plane == 0 { 16 } else { 8 };
        let x = (k % self.mw * size + area.x) as i32;
        let y = (k / self.mw * size + area.y) as i32;
        let view = self.view(dir, plane, parity)?;
        if !self.s.advanced && plane == 0 {
            // Main profile repeats only one macroblock around the picture,
            // but keeps the position between samples.
            v[0] = 4 * (v[0] >> 2).clamp(-16 - x, view.w - x) + (v[0] & 3);
            v[1] = 4 * (v[1] >> 2).clamp(-16 - y, view.h - y) + (v[1] & 3);
        }
        let mode = (plane == 0 && self.p.cubic, self.p.rounding);
        view.fetch((x, y), v, area, mode, &mut out[plane], average);
        Some(())
    }
    // Compensate a macroblock of a progressive picture or a field with one
    // vector or with four for luma.
    fn compensate(
        &self,
        k: usize,
        dir: usize,
        split: bool,
        out: &mut Block,
        average: bool,
    ) -> Option<()> {
        let p = self.p;
        let own = usize::from(p.bottom);
        let parity = |same: bool| p.field().then_some(if same { own } else { 1 - own });
        // Lines of opposite fields lie half a line apart.
        let shift = |mut v: Vector, same: bool| {
            if p.field() && !same {
                v[1] += 4 * own as i32 - 2
            }
            v
        };
        let side = if split { 8 } else { 16 };
        for part in 0..if split { 4 } else { 1 } {
            if self.intra[k] & (32 >> part) != 0 {
                continue;
            }
            let i = 4 * k + part;
            let same = self.same[dir][i].unwrap_or(true);
            let area = Area {
                x: part % 2 * 8,
                y: part / 2 * 8,
                w: side,
                h: side,
                step: 1,
            };
            let v = shift(self.mv[dir][i], same);
            self.predict(dir, 0, k, v, parity(same), area, out, average)?
        }
        let (v, same) = self.dominant(dir, k);
        let mut v = shift(v.map(halve), same);
        if self.s.fast_uv {
            // The second prediction of an average rounds the other way.
            v = v.map(|t| {
                if average {
                    t + (t & 1) * t.signum()
                } else {
                    t - (t & 1) * t.signum()
                }
            })
        }
        let area = Area {
            x: 0,
            y: 0,
            w: 8,
            h: 8,
            step: 1,
        };
        for plane in [1, 2] {
            self.predict(dir, plane, k, v, parity(same), area, out, average)?
        }
        Some(())
    }
    // The vector for chroma: the median of those which refer to the field
    // that most of them use.
    fn dominant(&self, dir: usize, k: usize) -> (Vector, bool) {
        let valid = |j: &usize| self.intra[k] & (32 >> j) == 0;
        let same = |j: &usize| self.same[dir][4 * k + j].unwrap_or(true);
        let most = 2 * (0..4).filter(valid).filter(same).count() >= 4 || !self.p.field();
        let list: Vec<Vector> = (0..4)
            .filter(valid)
            .filter(|j| same(j) == most)
            .map(|j| self.mv[dir][4 * k + j])
            .collect();
        let n = list.len();
        if n < 2 {
            return ([0; 2], most);
        }
        let v = std::array::from_fn(|axis| {
            let mut a = [i32::MAX; 4];
            for (a, v) in a.iter_mut().zip(&list) {
                *a = v[axis]
            }
            a.sort_unstable();
            (a[(n - 1) / 2] + a[n / 2]) / 2
        });
        (v, most)
    }
    // Vectors for the parts of a macroblock in an interlaced frame.
    fn interlaced(&self, k: usize, dirs: [usize; 2], out: &mut Block, average: bool) -> Option<()> {
        let quad = !self.paired[k]
            && self.mv[dirs[0]][4 * k..4 * k + 4]
                .windows(2)
                .any(|v| v[0] != v[1]);
        for plane in 0..3 {
            let size = if plane == 0 { 16 } else { 8 };
            if !self.paired[k] && !quad {
                let v = self.mv[dirs[0]][4 * k];
                let v = if plane == 0 { v } else { v.map(halve) };
                let area = Area {
                    x: 0,
                    y: 0,
                    w: size,
                    h: size,
                    step: 1,
                };
                self.predict(dirs[0], plane, k, v, None, area, out, average)?;
                continue;
            }
            for part in 0..4 {
                let dir = dirs[part / 2];
                let mut v = self.mv[dir][4 * k + part];
                let mut area = Area {
                    x: part % 2 * size / 2,
                    y: part / 2 * size / 2,
                    w: size / 2,
                    h: size / 2,
                    step: 1,
                };
                if quad {
                    if plane > 0 {
                        v = v.map(halve)
                    }
                    self.predict(dir, plane, k, v, None, area, out, average)?;
                    continue;
                }
                if plane > 0 {
                    // Fields keep their parity in the integer part.
                    const FIELD: [i32; 16] = [0, 0, 1, 2, 4, 4, 5, 6, 2, 2, 3, 8, 6, 6, 7, 12];
                    v = [halve(v[0]), (v[1] >> 4) * 8 + FIELD[(v[1] & 15) as usize]]
                }
                let f = part / 2;
                let line = (k / self.mw * size + f) as i32 + (v[1] >> 2);
                let view = self.view(dir, plane, Some((line & 1) as usize))?;
                area.y = f;
                area.step = 2;
                let x = (k % self.mw * size + area.x) as i32;
                view.fetch(
                    (x, line >> 1),
                    [v[0], v[1] & 3],
                    area,
                    (plane == 0, self.p.rounding),
                    &mut out[plane],
                    average,
                );
            }
        }
        Some(())
    }
    fn put(&mut self, k: usize, out: &Block) {
        let (x, y) = (k % self.mw, k / self.mw);
        for (plane, block) in out.iter().enumerate() {
            let n = if plane == 0 { 16 } else { 8 };
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let start = self.offset * stride + n * (y * line + x);
            for (i, row) in block.chunks_exact(16).take(n).enumerate() {
                self.frame.planes[plane][start + i * line..][..n].copy_from_slice(&row[..n])
            }
        }
    }
    fn conceal(&mut self, k: usize) {
        self.intra[k] = 0;
        self.fields[k] = false;
        self.paired[k] = false;
        for dir in 0..2 {
            self.mv[dir][4 * k..4 * k + 4].fill([0; 2]);
            self.same[dir][4 * k..4 * k + 4].fill(Some(true))
        }
        let mut out = [[128; 256]; 3];
        let dir = usize::from(self.refs[0].is_none());
        let _ = self.compensate(k, dir, false, &mut out, false);
        self.put(k, &out);
        // Nothing is left to smooth.
        for j in 0..6 {
            let (plane, start, line) = self.place(k, j);
            if !self.wide[plane].is_empty() {
                for i in 0..8 {
                    self.wide[plane][start + i * line..][..8].fill(i16::MIN)
                }
            }
        }
    }
    fn macroblock(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        if matches!(p.kind, I | BI) {
            return self.independent(b, k);
        }
        match (p.kind, p.interlaced, p.field()) {
            (_, true, _) => self.frame_block(b, k),
            (_, _, true) => self.field_block(b, k),
            (P, ..) => self.predicted(b, k),
            _ => self.bidirectional(b, k),
        }
    }
    fn independent(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        if p.interlaced {
            self.fields[k] = Self::flag(&p.kinds, b, k)?
        }
        let mut mask = book(b, 91)?;
        let ac = Self::flag(&p.ac, b, k)?;
        // The intra mask doubles as the choice of blocks to smooth.
        self.intra[k] = 63;
        if p.selective && !Self::flag(&p.smooth, b, k)? {
            self.intra[k] = 0
        }
        let q = self.quantizer(b, k)?;
        // Coded flags of luma are predicted.
        let cols = 2 * self.mw;
        for j in 0..4 {
            let (x, y) = self.cell(k, j);
            let at = y * cols + x;
            let left = x > 0 && self.coded[at - 1];
            let up = y > 2 * self.top && self.coded[at - cols];
            let diagonal = x > 0 && y > 2 * self.top && self.coded[at - cols - 1];
            let guess = if diagonal == up { left } else { up };
            mask ^= usize::from(guess) << (5 - j);
            self.coded[at] = mask & (32 >> j) != 0
        }
        for j in 0..6 {
            self.intra_block(b, k, j, q, mask & (32 >> j) != 0, ac)?
        }
        Some(())
    }
    // A differential vector of a progressive picture, section 8.3.5.2.
    fn difference(&self, b: &mut Bits, code: usize) -> Option<Vector> {
        const BITS: [usize; 6] = [0, 2, 3, 4, 5, 8];
        const BASE: [i32; 6] = [0, 1, 3, 7, 15, 31];
        let half = usize::from(self.p.halfpel);
        let mut d = [0; 2];
        // The last code says that a block has no vector.
        if code > 35 {
            return None;
        }
        for (i, d) in d.iter_mut().enumerate() {
            let part = if i == 0 { code % 6 } else { code / 6 };
            let value = if code == 35 {
                b.get(WIDTHS[self.p.range][i] - half)? as i32
            } else if part == 0 {
                0
            } else {
                let extra = b.get(BITS[part] - if part == 5 { half } else { 0 })? as i32;
                let v = BASE[part] + (extra >> 1);
                if extra & 1 == 0 { v } else { -v }
            };
            *d = value << half;
        }
        Some(d)
    }
    // One of interlaced pictures, sections 10.3.5.4.2 and 10.5.4.3. The
    // second result asks for the less likely reference field.
    fn delta(&self, b: &mut Bits) -> Option<(Vector, bool)> {
        let p = self.p;
        let widths = WIDTHS[p.range];
        let (code, last) = if p.two {
            (CODES.double[p.vectors].read(b)?, 125)
        } else {
            (CODES.single[p.vectors].read(b)?, 71)
        };
        let mut flip = false;
        let mut d = [0; 2];
        if code == last {
            d = [b.get(widths[0])? as i32, b.get(widths[1])? as i32];
            if p.two {
                flip = d[1] & 1 != 0;
                d[1] = (d[1] + 1) >> 1
            }
        } else {
            let mut row = (code + 1) / 9;
            if p.two {
                flip = row & 1 != 0;
                row >>= 1
            }
            for (axis, n) in [(0, (code + 1) % 9), (1, row)] {
                if n > 0 {
                    let extra = p.extend >> axis & 1;
                    let bits = b.get(n + extra)? as i32;
                    let v = (1 << (n - 1 + extra)) - extra as i32 + (bits >> 1);
                    d[axis] = if bits & 1 == 0 { v } else { -v }
                }
            }
        }
        if p.halfpel {
            d = d.map(|v| 2 * v)
        }
        Some((d, flip))
    }
    // Entries of the neighbours above, to the left and above to the side,
    // figures 115 and 116.
    fn neighbours(&self, k: usize, j: usize, split: bool) -> [Option<usize>; 3] {
        let w = self.mw;
        let i = 4 * k;
        let (x, y) = (k % w, k / w);
        let up = (y > self.top).then(|| i.wrapping_sub(4 * w));
        let left = (x > 0).then(|| i - 4);
        let right = x + 1 == w;
        match (j, split) {
            (0, false) => {
                let side = up.filter(|_| w > 1).map(|u| {
                    if !right {
                        u + 6
                    } else if self.p.field() {
                        u - 2
                    } else {
                        u - 1
                    }
                });
                [up.map(|u| u + 2), left.map(|l| l + 1), side]
            }
            (0, true) => [
                up.map(|u| u + 2),
                left.map(|l| l + 1),
                up.map(|u| if x == 0 { u + 3 } else { u - 1 }),
            ],
            (1, _) => [
                up.map(|u| u + 3),
                Some(i),
                up.map(|u| if right { u + 2 } else { u + 6 }),
            ],
            (2, _) => [Some(i), left.map(|l| l + 3), Some(i + 1)],
            _ => [Some(i + 1), Some(i + 2), Some(i)],
        }
    }
    // Scale a vector which refers to the other field, tables 113 to 115.
    fn scale(&self, v: i32, axis: usize, same: bool, dir: usize) -> i32 {
        const FIRST: [[i32; 7]; 4] = [
            [128, 512, 219, 32, 8, 37, 10],
            [192, 341, 236, 48, 12, 20, 5],
            [213, 307, 242, 53, 13, 14, 4],
            [224, 293, 245, 56, 14, 11, 3],
        ];
        const SECOND: [[i32; 7]; 4] = [
            [128, 512, 219, 32, 8, 37, 10],
            [64, 1024, 204, 16, 4, 52, 13],
            [43, 1536, 200, 11, 3, 56, 14],
            [32, 2048, 198, 8, 2, 58, 15],
        ];
        const BACKWARD: [[i32; 7]; 4] = [
            [171, 384, 230, 43, 11, 26, 7],
            [205, 320, 239, 51, 13, 17, 4],
            [219, 299, 244, 55, 14, 12, 3],
            [228, 288, 246, 57, 14, 10, 3],
        ];
        let p = self.p;
        let half = u32::from(p.halfpel);
        let v = v >> half;
        let distance = p.distances[dir].min(3);
        // The first field of a B picture reverses both roles for the future.
        let backward = p.kind == B && !p.second && dir == 1;
        let t = if backward {
            BACKWARD
        } else if (dir == 1) != p.second {
            SECOND
        } else {
            FIRST
        }[distance];
        if same == backward {
            return (v * t[0] >> 8) << half;
        }
        let scaled = if v.abs() > [255, 63][axis] {
            v
        } else if v.abs() < t[3 + axis] {
            v * t[1] >> 8
        } else {
            (v * t[2] >> 8) + if v < 0 { -t[5 + axis] } else { t[5 + axis] }
        };
        let limit = 1 << (WIDTHS[p.range][axis] - 1 - axis);
        let bias = i32::from(axis == 1 && p.bottom && !same);
        scaled.clamp(bias - limit, limit - 1 + bias) << half
    }
    // Predict and store a vector of a field, section 10.3.5.4.3, for one
    // block or for all four.
    fn field_vector(
        &mut self,
        b: &mut Bits,
        (k, j): (usize, usize),
        split: bool,
        dir: usize,
        (delta, flip): (Vector, bool),
    ) -> Option<()> {
        let p = self.p;
        let [a, c, d] = self
            .neighbours(k, j, split)
            .map(|i| i.and_then(|i| Some((self.mv[dir][i], self.same[dir][i]?))));
        let same = if p.two {
            let near = [a, c, d].iter().flatten().filter(|v| v.1).count();
            let far = [a, c, d].iter().flatten().count() - near;
            (near > far) != flip
        } else {
            p.same
        };
        let scaled = |v: Option<(Vector, bool)>| {
            v.map(|(v, s)| {
                if s == same {
                    v
                } else {
                    [
                        self.scale(v[0], 0, same, dir),
                        self.scale(v[1], 1, same, dir),
                    ]
                }
            })
        };
        let (a, c, d) = (scaled(a), scaled(c), scaled(d));
        let mut v = match (a, c, d) {
            (None, None, None) => [0; 2],
            (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => v,
            _ => {
                let [a, c, d] = [a, c, d].map(Option::unwrap_or_default);
                [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
            }
        };
        if p.kind == P
            && let (Some(a), Some(c)) = (a, c)
            && [a, c]
                .iter()
                .any(|n| (v[0] - n[0]).abs() + (v[1] - n[1]).abs() > 32)
        {
            v = if b.flag()? { a } else { c }
        }
        let widths = WIDTHS[p.range];
        // Half sample vectors have the same range in their own unit.
        let half = usize::from(p.halfpel);
        let bias = i32::from(!same && p.bottom) << half;
        let i = 4 * k + j;
        let end = if split { i + 1 } else { i + 4 };
        let v = [
            wrap(v[0] + delta[0], 1 << (widths[0] - 1) << half),
            wrap(
                v[1] + delta[1] - bias,
                1 << (widths[1] - 1 - usize::from(p.two)) << half,
            ) + bias,
        ];
        self.mv[dir][i..end].fill(v);
        self.same[dir][i..end].fill(Some(same));
        Some(())
    }
    fn residuals(&mut self, b: &mut Bits, k: usize, q: usize, mask: usize) -> Option<()> {
        for j in 0..6 {
            if mask & (32 >> j) != 0 {
                self.residual(b, k, j, q)?
            }
        }
        Some(())
    }
    fn direct(&self, v: i32, dir: usize) -> i32 {
        let scale = self.p.fraction - 256 * dir as i32;
        if self.p.halfpel {
            2 * ((v * scale + 255) >> 9)
        } else {
            (v * scale + 128) >> 8
        }
    }
    fn field_block(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let modes = if p.mixed {
            &CODES.field_mixed
        } else {
            &CODES.field_one
        };
        let mode = modes[p.modes].read(b)?;
        if mode < 2 {
            let q = self.quantizer(b, k)?;
            let ac = b.flag()?;
            let mask = if mode == 1 {
                CODES.pattern[p.pattern].read(b)?
            } else {
                0
            };
            return self.intra_all(b, k, q, mask, ac);
        }
        let split = mode >= 6;
        let coded = matches!(mode, 4 | 5 | 7);
        // Predictions by direction.
        let mut used = [true, false];
        let mut both = false;
        let mut direct = false;
        if p.kind == B && !Self::flag(&p.kinds, b, k)? {
            used = [false, true];
            if !split {
                match table(b)? {
                    0 => (),
                    1 => {
                        direct = true;
                        used = [true; 2]
                    }
                    _ => {
                        used = [true; 2];
                        both = b.flag()?
                    }
                }
            }
        }
        let zero = ([0; 2], false);
        if direct {
            let own = usize::from(p.bottom);
            let next = self.refs[1]?;
            let (v, same) = match next.fields[own].get(k) {
                Some(&v) => v,
                // The other anchor consists of a frame.
                None => {
                    let k = (k / self.mw * 2).min(next.motion.len() / self.mw - 1) * self.mw
                        + k % self.mw;
                    (next.motion[k][0], true)
                }
            };
            for dir in 0..2 {
                let v = v.map(|v| self.direct(v, dir));
                self.mv[dir][4 * k..4 * k + 4].fill(v);
                self.same[dir][4 * k..4 * k + 4].fill(Some(same))
            }
        } else if split {
            let mask = CODES.quad[p.fours].read(b)?;
            let dir = usize::from(!used[0]);
            for j in 0..4 {
                let d = if mask & (8 >> j) != 0 {
                    self.delta(b)?
                } else {
                    zero
                };
                self.field_vector(b, (k, j), true, dir, d)?
            }
            if p.kind == B {
                self.field_vector(b, (k, 0), false, 1 - dir, zero)?
            }
        } else {
            let mut d = [zero; 2];
            let dir = usize::from(!used[0]);
            if mode & 1 != 0 {
                d[dir] = self.delta(b)?
            }
            if both {
                d[1] = self.delta(b)?
            }
            for (dir, d) in d.into_iter().enumerate() {
                if dir == 0 || p.kind == B {
                    self.field_vector(b, (k, 0), false, dir, d)?
                }
            }
        }
        self.finish(b, k, used, split, coded)
    }
    // Prediction and residual of a macroblock without intra blocks in
    // progressive pictures and fields, and what the filter needs.
    fn finish(
        &mut self,
        b: &mut Bits,
        k: usize,
        used: [bool; 2],
        split: bool,
        coded: bool,
    ) -> Option<()> {
        let p = self.p;
        let mut out = [[0; 256]; 3];
        for dir in 0..2 {
            if used[dir] {
                self.compensate(k, dir, split, &mut out, dir == 1 && used[0])?
            }
        }
        self.put(k, &out);
        self.note(k);
        if coded {
            let mask = CODES.pattern[p.pattern].read(b)?;
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
    // Remember the motion of a macroblock of a P picture.
    fn note(&mut self, k: usize) {
        if self.p.kind != P {
            return;
        }
        let (v, same) = self.dominant(0, k);
        self.motion[k] = if self.p.field() {
            [v, [i32::from(!same); 2]]
        } else {
            [v; 2]
        };
        for j in 0..6 {
            let (x, y) = self.cell(k, j);
            let (plane, cols) = if j < 4 {
                (0, 2 * self.mw)
            } else {
                (j - 3, self.mw)
            };
            let (vector, same) = if j < 4 {
                (
                    self.mv[0][4 * k + j],
                    self.same[0][4 * k + j].unwrap_or(true),
                )
            } else {
                (v.map(halve), same)
            };
            let e = &mut self.edges[plane][y * cols + x];
            e.vector = vector.map(|v| v as i16);
            e.same = same
        }
    }
    // Clamp a vector of a progressive picture to the surroundings of the
    // picture, sections 8.3.5.3.4 and 8.4.5.
    fn pull(v: i32, at: usize, count: usize, unit: i32, border: i32) -> i32 {
        let origin = unit * at as i32;
        v.clamp(-border - origin, unit * count as i32 - 4 - origin)
    }
    fn predicted(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let (x, y) = (k % self.mw, k / self.mw);
        let split = p.mixed && Self::flag(&p.kinds, b, k)?;
        let skipped = Self::flag(&p.skips, b, k)?;
        let mut q = p.q;
        let mut mask = if split && !skipped {
            book(b, 119 + p.pattern)?
        } else {
            0
        };
        let mut intra = 0u8;
        let mut ac = false;
        let mut coded = false;
        for j in 0..if split { 4 } else { 1 } {
            let symbol = if skipped || split && mask & (32 >> j) == 0 {
                0
            } else {
                book(b, 115 + p.vectors)? + 1
            };
            let more = symbol >= 37;
            if split && !more {
                mask &= !(32 >> j)
            }
            coded = more;
            if symbol % 37 == 36 {
                intra |= if split { 32 >> j } else { 63 };
                continue;
            }
            let d = self.difference(b, symbol % 37)?;
            let i = 4 * k + j;
            let [a, c, side] = self
                .neighbours(k, j, split)
                .map(|i| i.map(|i| self.mv[0][i]));
            let mut v = match (a, c, side) {
                (Some(a), c, Some(d)) => {
                    let c = c.unwrap_or_default();
                    [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
                }
                (a, c, _) => a.or(c).unwrap_or_default(),
            };
            let border = if split { 28 } else { 60 };
            v[0] = Self::pull(v[0], 2 * x + j % 2, 2 * self.mw, 32, border);
            v[1] = Self::pull(v[1], 2 * y + j / 2, 2 * self.mh, 32, border);
            if let (Some(a), Some(c)) = (a, c)
                && [a, c]
                    .iter()
                    .any(|n| (v[0] - n[0]).abs() + (v[1] - n[1]).abs() > 32)
            {
                v = if b.flag()? { a } else { c }
            }
            for axis in 0..2 {
                v[axis] = wrap(v[axis] + d[axis], 1 << (WIDTHS[p.range][axis] - 1))
            }
            let end = if split { i + 1 } else { i + 4 };
            self.mv[0][i..end].fill(v)
        }
        if split {
            let count = (intra & 60).count_ones();
            if count > 2 {
                intra |= 3
            }
            self.intra[k] = intra;
            let inter = mask & !(intra as usize) != 0;
            if intra != 0 || inter {
                q = self.quantizer(b, k)?;
                let near = (0..6).any(|j| {
                    let cols = if j < 4 { 2 * self.mw } else { self.mw };
                    let first = if j < 4 { 2 * self.top } else { self.top };
                    let (x, y) = self.cell(k, j);
                    let intra_at = |x: usize, y: usize| {
                        let k = if j < 4 {
                            y / 2 * self.mw + x / 2
                        } else {
                            y * cols + x
                        };
                        let j = if j < 4 { y % 2 * 2 + x % 2 } else { j };
                        self.intra[k] & (32 >> j) != 0
                    };
                    intra & (32 >> j) != 0
                        && (x > 0 && intra_at(x - 1, y) || y > first && intra_at(x, y - 1))
                });
                ac = near && b.flag()?
            }
            if inter {
                self.first_shape(b)?
            }
        } else if intra != 0 {
            self.intra[k] = 63;
            if !coded {
                q = self.quantizer(b, k)?
            }
            ac = b.flag()?;
            if coded {
                mask = book(b, 119 + p.pattern)?;
                q = self.quantizer(b, k)?
            }
            return self.intra_all(b, k, q, mask, ac);
        } else if coded {
            mask = book(b, 119 + p.pattern)?;
            q = self.quantizer(b, k)?;
            self.first_shape(b)?
        }
        self.note(k);
        if intra != 63 {
            let mut out = [[0; 256]; 3];
            self.compensate(k, 0, split, &mut out, false)?;
            self.put(k, &out)
        }
        for j in 0..6 {
            let on = mask & (32 >> j) != 0;
            if intra & (32 >> j) != 0 {
                self.intra_block(b, k, j, q, on, ac)?
            } else if on {
                self.residual(b, k, j, q)?
            }
        }
        Some(())
    }
    fn bidirectional(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let (x, y) = (k % self.mw, k / self.mw);
        let direct = Self::flag(&p.kinds, b, k)?;
        let skipped = Self::flag(&p.skips, b, k)?;
        let mut symbol = 0;
        if !direct && !skipped {
            symbol = book(b, 115 + p.vectors)? + 1
        }
        if symbol % 37 == 36 {
            let coded = symbol >= 37;
            let mut q = 0;
            if !coded {
                q = self.quantizer(b, k)?
            }
            let ac = b.flag()?;
            let mut mask = 0;
            if coded {
                mask = book(b, 119 + p.pattern)?;
                q = self.quantizer(b, k)?
            }
            return self.intra_all(b, k, q, mask, ac);
        }
        let first = self.difference(b, symbol % 37)?;
        let mut used = [true; 2];
        let mut d = [[0; 2]; 2];
        let mut coded = symbol >= 37;
        if direct {
            coded = !skipped
        } else {
            let near = usize::from(p.fraction >= 128);
            match table(b)? {
                0 => used[1 - near] = false,
                1 => used[near] = false,
                _ => (),
            }
            d[usize::from(used[1])] = first;
            if used == [true; 2] && coded {
                let symbol = book(b, 115 + p.vectors)? + 1;
                d[0] = self.difference(b, symbol % 37)?;
                coded = symbol >= 37
            }
        }
        // Without a vector of its own a direction takes the direct one.
        let next = self.refs[1]?.motion.get(k)?[0];
        for dir in 0..2 {
            let mut v = next.map(|v| self.direct(v, dir));
            v[0] = Self::pull(v[0], x, self.mw, 64, 60);
            v[1] = Self::pull(v[1], y, self.mh, 64, 60);
            if used[dir] && !direct {
                let [a, c, side] = self
                    .neighbours(k, 0, false)
                    .map(|i| i.map(|i| self.mv[dir][i]));
                v = match (a, c, side) {
                    (Some(a), c, Some(d)) => {
                        let c = c.unwrap_or_default();
                        [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
                    }
                    (a, c, _) => a.or(c).unwrap_or_default(),
                };
                let unit = if self.s.advanced { 64 } else { 32 };
                v[0] = Self::pull(v[0], x, self.mw, unit, unit - 4);
                v[1] = Self::pull(v[1], y, self.mh, unit, unit - 4);
                for axis in 0..2 {
                    v[axis] = wrap(v[axis] + d[dir][axis], 1 << (WIDTHS[p.range][axis] - 1))
                }
            }
            self.mv[dir][4 * k..4 * k + 4].fill(v)
        }
        let mut out = [[0; 256]; 3];
        for dir in 0..2 {
            if used[dir] {
                self.compensate(k, dir, false, &mut out, dir == 1 && used[0])?
            }
        }
        self.put(k, &out);
        if coded {
            let mask = book(b, 119 + p.pattern)?;
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
    // Predict the vector of a block, or of a field of a macroblock, in an
    // interlaced frame. Figures 134–147: candidates for a frame average both
    // fields of the neighbouring column, those for a field keep its parity.
    fn frame_vector(&self, k: usize, slot: usize, dir: usize) -> Vector {
        let w = self.mw;
        let field = self.paired[k];
        let mut a = [[0; 2]; 3];
        let mut n = 0;
        let mut add = |k: usize, at: usize| {
            if self.intra[k] != 0 {
                return;
            }
            let v = &self.mv[dir][4 * k..4 * k + 4];
            a[n] = if !self.paired[k] {
                v[at]
            } else if field {
                v[(slot & 2) + (at & 1)]
            } else {
                let x = at & 1;
                std::array::from_fn(|j| (v[x][j] + v[2 + x][j] + 1) >> 1)
            };
            n += 1
        };
        if slot & 1 != 0 {
            add(k, slot - 1)
        } else if k % w != 0 {
            add(k - 1, slot + 1)
        }
        if !field && slot >= 2 {
            add(k, 0);
            add(k, 1)
        } else if k / w > self.top {
            add(k - w, 2 + (slot & 1));
            if k % w + 1 < w {
                add(k - w + 1, 2)
            } else if w > 1 {
                add(k - w - 1, 3)
            }
        }
        let middle = || std::array::from_fn(|j| median(a[0][j], a[1][j], a[2][j]));
        if !field {
            return if n < 2 { a[0] } else { middle() };
        }
        let same = |v: &Vector| v[1] & 4 == 0;
        let near = a[..n].iter().filter(|v| same(v)).count();
        if n == 3 && (near == 0 || near == 3) {
            return middle();
        }
        a[..n]
            .iter()
            .find(|v| same(v) == (near * 2 >= n))
            .copied()
            .unwrap_or_default()
    }
    fn frame_block(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let bidir = p.kind == B;
        let skipped = Self::flag(&p.skips, b, k)?;
        // Up to three choices each for one vector, two or four vectors for
        // frames or fields, and intra.
        let kind = if skipped {
            2
        } else if p.mixed {
            CODES.four[p.modes].read(b)?
        } else {
            CODES.one[p.modes].read(b)?
        };
        if kind == if p.mixed { 14 } else { 8 } {
            self.fields[k] = b.flag()?;
            let mask = if b.flag()? {
                CODES.pattern[p.pattern].read(b)?
            } else {
                0
            };
            let ac = b.flag()?;
            let q = self.quantizer(b, k)?;
            return self.intra_all(b, k, q, mask, ac);
        }
        let quad = kind >= 8;
        let two = matches!(kind, 5..=7 | 11..=13);
        self.fields[k] = matches!(kind, 1 | 4 | 6 | 7 | 9 | 12 | 13);
        self.paired[k] = two;
        let direct = bidir && Self::flag(&p.kinds, b, k)?;
        let mut used = [true, false];
        let mut switch = false;
        if direct {
            used = [true; 2]
        } else if bidir {
            let near = usize::from(p.fraction >= 128);
            used = match table(b)? {
                0 => [near == 0, near == 1],
                1 => [near == 1, near == 0],
                _ => [true; 2],
            };
            switch = two && used != [true; 2] && b.flag()?
        }
        let both = used == [true; 2];
        let mask = if matches!(kind, 2 | 7 | 10 | 13) {
            0
        } else {
            CODES.pattern[p.pattern].read(b)?
        };
        // One bit for each vector, the first on top.
        let mut present = if skipped || direct {
            0
        } else if quad || both && two {
            CODES.quad[p.fours].read(b)?
        } else if both || two {
            CODES.pair[p.twos].read(b)? << 2
        } else {
            usize::from(kind < 3) << 3
        };
        let dir = usize::from(!used[0]);
        let dirs = [dir, if switch { 1 - dir } else { dir }];
        if direct {
            let next = *self.refs[1]?.motion.get(k)?;
            for dir in 0..2 {
                for j in 0..4 {
                    let v = next[if two { j / 2 } else { 0 }];
                    self.mv[dir][4 * k + j] = v.map(|v| self.direct(v, dir))
                }
            }
        } else {
            let mut vector = |w: &mut Self, b: &mut Bits, dir: usize, slot: usize, n: usize| {
                let mut v = w.frame_vector(k, slot, dir);
                if present & 8 != 0 {
                    let (d, _) = w.delta(b)?;
                    for axis in 0..2 {
                        v[axis] = wrap(v[axis] + d[axis], 1 << (WIDTHS[p.range][axis] - 1))
                    }
                }
                present <<= 1;
                w.mv[dir][4 * k + slot..][..n].fill(v);
                Some(())
            };
            if quad {
                for part in 0..4 {
                    vector(self, b, 0, part, 1)?
                }
            } else if two && both {
                for (dir, slot) in [(0, 0), (1, 0), (0, 2), (1, 2)] {
                    vector(self, b, dir, slot, 2)?
                }
            } else if two {
                vector(self, b, dirs[0], 0, 2)?;
                vector(self, b, dirs[1], 2, 2)?;
                if switch {
                    // Each direction repeats the only vector it has.
                    let v = self.mv[dirs[0]][4 * k];
                    self.mv[dirs[0]][4 * k + 2..4 * k + 4].fill(v);
                    let v = self.mv[dirs[1]][4 * k + 2];
                    self.mv[dirs[1]][4 * k..4 * k + 2].fill(v)
                } else if bidir {
                    vector(self, b, 1 - dir, 0, 2)?;
                    vector(self, b, 1 - dir, 2, 2)?
                }
            } else if both {
                vector(self, b, 0, 0, 4)?;
                vector(self, b, 1, 0, 4)?
            } else {
                vector(self, b, dir, 0, 4)?;
                if bidir {
                    // Predicted like a first field, for the neighbours.
                    self.paired[k] = true;
                    let v = self.frame_vector(k, 0, 1 - dir);
                    self.paired[k] = false;
                    self.mv[1 - dir][4 * k..4 * k + 4].fill(v)
                }
            }
        }
        if !bidir {
            self.motion[k] = [self.mv[0][4 * k], self.mv[0][4 * k + 2]]
        }
        let mut out = [[0; 256]; 3];
        self.interlaced(k, dirs, &mut out, false)?;
        if both {
            self.interlaced(k, [1; 2], &mut out, true)?
        }
        self.put(k, &out);
        if mask != 0 {
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
    // Smooth the edges between intra blocks, section 8.5. Samples are only
    // clamped after both directions.
    fn smooth(&mut self, starts: &[usize]) {
        let p = self.p;
        if !p.overlap {
            return;
        }
        for plane in 0..3 {
            let mb = if plane == 0 { 2 } else { 1 };
            let (cols, rows) = (mb * self.mw, mb * self.mh);
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let base = self.offset * stride;
            let on = |x: usize, y: usize| {
                let bits = self.intra[y / mb * self.mw + x / mb];
                bits & if plane == 0 {
                    32 >> (y % 2 * 2 + x % 2)
                } else {
                    4 >> plane
                } != 0
            };
            let wide = &mut self.wide[plane];
            for vertical in [true, false] {
                // Interlaced frames only smooth sideways.
                if p.interlaced && !vertical {
                    break;
                }
                let (dx, dy, d, step) = if vertical {
                    (1, 0, 1, line)
                } else {
                    (0, 1, line, 1)
                };
                for y in dy..rows {
                    if !vertical && y % mb == 0 && starts.contains(&(y / mb)) {
                        continue;
                    }
                    for x in dx..cols {
                        if !on(x, y) || !on(x - dx, y - dy) {
                            continue;
                        }
                        for i in 0..8 {
                            let at = base + 8 * (y * line + x) + i * step;
                            // Lost macroblocks have nothing to smooth.
                            if wide[at] == i16::MIN || wide[at - d] == i16::MIN {
                                continue;
                            }
                            let outer = wide[at + d] - wide[at - 2 * d];
                            let inner = outer + wide[at] - wide[at - d];
                            let r = 4 - (i % 2) as i16;
                            let a = (outer + r) >> 3;
                            let b = (inner + 7 - r) >> 3;
                            wide[at - 2 * d] += a;
                            wide[at - d] += b;
                            wide[at] -= b;
                            wide[at + d] -= a
                        }
                    }
                }
            }
            for (o, &v) in self.frame.planes[plane].iter_mut().zip(&*wide) {
                if v != i16::MIN {
                    *o = (v as i32 + 128).clamp(0, 255) as u8
                }
            }
        }
    }
    fn deblock(&mut self, starts: &[usize]) {
        let p = self.p;
        for plane in 0..3 {
            let mb = if plane == 0 { 2 } else { 1 };
            let cols = mb * self.mw;
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let data = &mut self.frame.planes[plane][self.offset * stride..];
            for (i, &start) in starts.iter().enumerate() {
                let end = starts.get(i + 1).copied().unwrap_or(self.mh);
                if p.interlaced {
                    filter_fields(
                        data,
                        stride,
                        p.q,
                        &self.fields,
                        &self.splits,
                        plane,
                        8 * mb * start..8 * mb * end,
                    )
                } else {
                    let edges = match (p.kind, p.field()) {
                        (P, _) | (B, true) => &self.edges[plane][..],
                        _ => &[],
                    };
                    filter_edges(
                        data,
                        line,
                        (cols, mb * start..mb * end),
                        p.q,
                        edges,
                        p.kind == B,
                    )
                }
            }
        }
    }
}
impl Cell {
    // Predictors from blocks with another quantizer are scaled with rounded
    // reciprocals, section 8.1.3.9.
    fn scaled(mut self, q: usize, half: &dyn Fn(usize) -> i32) -> Self {
        if self.q == q {
            return self;
        }
        let scale = |v: i32, old: i32, new: i32| {
            let recip = ((1 << 18) + new / 2) / new;
            ((v as i64 * old as i64 * recip as i64 + 0x20000) >> 18) as i32
        };
        self.dc = scale(self.dc, dc_step(self.q), dc_step(q));
        let step = |q: usize| 2 * q as i32 + half(q) - 1;
        let (old, new) = (step(self.q), step(q));
        if old != new {
            for v in self.edges.iter_mut().flatten() {
                *v = scale(*v, old, new)
            }
        }
        self
    }
}

/// Random access to elementary streams and to RCV files, which store Simple
/// and Main profile with sizes in front of the pictures.
pub(crate) struct Indexed {
    decoder: Decoder,
    /// Position, size and type.
    entries: Vec<(u64, usize, usize)>,
    keys: Vec<usize>,
    order: Vec<usize>,
    next: usize,
    /// Entries of the two references and pictures to show for them.
    held: [Option<(usize, Decoder)>; 2],
    fps: f64,
}
/// Whether a file starts like either kind.
pub(crate) fn probe(h: &[u8]) -> bool {
    h.starts_with(&[0, 0, 1, 15])
        || h.len() >= 16
            && matches!(h[3], 0x85 | 0xc5)
            && (4..=32).contains(&word(h, 4).unwrap_or(0))
            && h[8] >> 6 < 2
}
fn word(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}
use std::io::{Read, Seek, SeekFrom};
impl Indexed {
    pub(crate) fn scan<R: Read + Seek>(reader: &mut R) -> Option<Self> {
        reader.rewind().ok()?;
        let mut head = vec![];
        reader.by_ref().take(4096).read_to_end(&mut head).ok()?;
        let mut entries = vec![];
        let decoder;
        let mut fps = 0.;
        if head.starts_with(&[0, 0, 1]) {
            decoder = Decoder::new(&head, 0, 0)?;
            reader.rewind().ok()?;
            Self::codes(reader, &decoder, &mut entries)?
        } else {
            let private = word(&head, 4)?;
            let private_data = head.get(8..8 + private)?;
            let size = 8 + private;
            decoder = Decoder::new(private_data, word(&head, size + 4)?, word(&head, size)?)?;
            let mut pos = size + 8;
            let newer = head[3] & 64 != 0;
            if newer {
                let more = word(&head, pos)?;
                // The last field is the frame rate, if known.
                fps = word(&head, pos + more)
                    .filter(|n| more == 12 && (1..=120).contains(n))
                    .unwrap_or(0) as f64;
                pos += 4 + more
            }
            let mut pos = pos as u64;
            let total = reader.seek(SeekFrom::End(0)).ok()?;
            let step = if newer { 8 } else { 4 };
            while pos + step <= total && entries.len() < 16_000_000 {
                crate::index::active()?;
                let mut h = [0; 13];
                reader.seek(SeekFrom::Start(pos)).ok()?;
                let n = (total - pos).min(step + 5) as usize;
                reader.read_exact(&mut h[..n]).ok()?;
                let size = word(&h, 0)? & 0xff_ffff;
                pos += step;
                let kind = decoder.kind(&h[step as usize..n]);
                let kind = if size == 0 { Some(2) } else { kind };
                entries.push((pos, size.min((total - pos) as usize), kind.unwrap_or(2)));
                pos += size as u64
            }
        }
        // Nothing can be decoded before the first intra picture.
        let first = entries.iter().position(|e| e.2 == 1)?;
        entries.drain(..first);
        let kinds: Vec<_> = entries.iter().map(|e| e.2).collect();
        let (keys, order) = crate::mpeg::arrange(&kinds, &vec![false; kinds.len()]);
        if fps == 0. {
            fps = decoder.fps()
        }
        Some(Self {
            decoder,
            entries,
            keys,
            order,
            next: 0,
            held: [None, None],
            fps: if fps > 0. { fps } else { 25. },
        })
    }
    // Find the pictures by their start codes. Headers belong to the next.
    fn codes<R: Read>(
        reader: &mut R,
        decoder: &Decoder,
        entries: &mut Vec<(u64, usize, usize)>,
    ) -> Option<()> {
        let mut buf = vec![0u8; 256 * 1024];
        let mut window = u64::MAX;
        let mut offset = 0u64;
        let mut lead = None;
        loop {
            crate::index::active()?;
            let n = reader.read(&mut buf).ok()?;
            // Codes at the very end still need to leave the window.
            let last = n == 0;
            for &byte in if last { &[0xff; 5] } else { &buf[..n] } {
                window = window << 8 | byte as u64;
                offset += 1;
                if window >> 16 & 0xff_ffff != 1 {
                    continue;
                }
                let start = offset - 5;
                match window >> 8 & 0xff {
                    14 | 15 => {
                        lead.get_or_insert(start);
                    }
                    13 => {
                        let at = lead.take().unwrap_or(start);
                        if entries.len() >= 16_000_000 {
                            return None;
                        }
                        if let Some(e) = entries.last_mut() {
                            e.1 = (at - e.0) as usize
                        }
                        let kind = decoder.kind(&[0, 0, 1, 13, byte])?;
                        entries.push((at, 0, kind))
                    }
                    _ => (),
                }
            }
            if last {
                break;
            }
        }
        let e = entries.last_mut()?;
        e.1 = (offset - 5 - e.0) as usize;
        Some(())
    }
    pub(crate) fn count(&self) -> usize {
        self.order.len()
    }
    pub(crate) fn load<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        let goal = *self.order.get(n)?;
        m.frames.clear();
        if m.w == 0 {
            let (w, h) = self.decoder.size();
            m.dimensions(w, h, self.fps)?
        }
        if let Some((_, d)) = self.held.iter().flatten().find(|h| h.0 == goal) {
            return d.present(m);
        }
        let key = self.keys[goal];
        if goal < self.next || self.next < key {
            self.decoder.reset();
            self.held = [None, None];
            self.next = key
        }
        loop {
            crate::index::active()?;
            let i = self.next;
            let (pos, len, kind) = self.entries[i];
            self.next += 1;
            if kind == 3 && i != goal {
                continue;
            }
            if len > 64 << 20 {
                return None;
            }
            let mut data = vec![0; len];
            reader.seek(SeekFrom::Start(pos)).ok()?;
            reader.read_exact(&mut data).ok()?;
            let before = self.decoder.concealed;
            let ok = self.decoder.decode(&data).is_some();
            if !ok || self.decoder.concealed > before {
                m.recovered += 1
            }
            if !ok && (!m.recovery || self.decoder.last.is_none()) {
                return None;
            }
            if kind != 3 {
                let shown = Decoder {
                    s: self.decoder.s,
                    last: self.decoder.last.clone(),
                    ..Default::default()
                };
                self.held.swap(0, 1);
                self.held[1] = Some((i, shown))
            }
            if i == goal {
                return self.decoder.present(m);
            }
        }
    }
}
pub(crate) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = std::io::Cursor::new(data);
    let mut s = Indexed::scan(&mut r)?;
    let mut frames = vec![];
    for i in 0..s.count() {
        s.load(&mut r, m, i)?;
        frames.append(&mut m.frames);
        if frames.len() * m.w * m.h * 3 > crate::LIMIT {
            return None;
        }
    }
    m.frames = frames;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertical_ac_and_rejection() {
        let header = [0x46, 0xa1, 0x80, 0x0d];
        let data = [0, 12, 242, 168, 51, 112, 16, 224];
        let mut d = Decoder::new(&header, 16, 16).unwrap();
        let mut m = Media::default();
        assert_eq!(d.kind(&data), Some(1));
        d.packet(&mut m, &data).unwrap();
        let luma = &d.last.as_ref().unwrap().planes[0];
        assert_eq!((luma[0], luma[7 * 16]), (180, 108));
        d.reset();
        // Predicted pictures need a reference.
        assert!(d.packet(&mut m, &[0x20, 0, 0, 0]).is_none());
        assert!(d.packet(&mut m, &data[..2]).is_none());
        assert!(Decoder::new(&header[..2], 16, 16).is_none());
        assert!(Decoder::new(&[0xc6, 0xa1, 0x80, 0x0d], 16, 16).is_none());
    }
    #[test]
    fn all_tile_values_and_differential_prediction() {
        // Exercise each prefix, including truncated and unused encodings.
        let mut masks = [0usize; 64];
        for bits in 0..8192u16 {
            let bytes = (bits << 3).to_be_bytes();
            let mut b = Bits::new(&bytes);
            b.end = 13;
            if let Some(mask) = tile(&mut b)
                && bits & ((1 << (13 - b.pos)) - 1) == 0
            {
                masks[mask as usize] += 1
            }
        }
        assert_eq!(masks, [1; 64]);
        assert!(tile(&mut Bits::new(&[0x18])).is_none());
        for (bytes, expected) in [
            ([0b01100100, 0], [true, false, false, false, false, false]),
            ([0b00001001, 0], [true, true, true, true, true, true]),
        ] {
            assert_eq!(
                bitplane(&mut Bits::new(&bytes), 3, 2).unwrap().unwrap(),
                expected
            );
        }
    }
    #[test]
    fn code_tables_are_prefix_free() {
        fn check<const N: usize>(tables: &'static [[u32; N]]) {
            for codes in tables {
                let book = Lookup::codes(codes);
                for (i, &code) in codes.iter().enumerate().filter(|c| *c.1 > 0) {
                    let width = code.ilog2() as usize;
                    let bytes = (code << (32 - width)).to_be_bytes();
                    let mut b = Bits::new(&bytes);
                    b.end = width;
                    assert_eq!((book.read(&mut b), b.pos), (Some(i), width));
                    b = Bits::new(&bytes);
                    b.end = width - 1;
                    assert_eq!(book.read(&mut b), None);
                }
            }
        }
        check(&FIELD_ONE);
        check(&FIELD_MIXED);
        check(&INTER_CBP);
        check(&QUAD_MASK);
        check(&PAIR_MASK);
        check(&INTER_ONE);
        check(&INTER_FOUR);
        check(&IMV);
        check(&FIELD_MV);
        check(&FIRST_SHAPE);
        check(&NEXT_SHAPE);
        check(&PARTS);
    }
    #[test]
    fn reject_invalid_quantizer_signalling() {
        for (mode, q, byte) in [(3, 1, 0), (2, 31, 0), (2, 5, 0xe0), (1, 30, 0x84)] {
            assert!(QuantMap::read(&mut Bits::new(&[byte]), mode, q).is_none());
        }
        assert!(QuantMap::read(&mut Bits::new(&[]), 1, 8).is_none());
        for byte in [0xe0, 0xc0] {
            assert!(
                QuantMap::Explicit
                    .block(&mut Bits::new(&[byte]), 29, 0, 0, 1, 1)
                    .is_none()
            );
        }
        for (n, mask) in [1, 2, 4, 8].into_iter().enumerate() {
            let map = QuantMap::Boundary(mask, 17);
            for (i, (x, y)) in [(0, 1), (1, 0), (2, 1), (1, 2), (1, 1)]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    map.block(&mut Bits::new(&[]), 8, x, y, 3, 3),
                    Some(if n == i { 17 } else { 8 })
                );
            }
        }
    }
}
