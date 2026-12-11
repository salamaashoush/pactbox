//! The graph that braids the chains: each block header
//! commits to the previous header of every adjacent chain, which is the
//! path an SPV proof walks from one chain to another.

use std::collections::VecDeque;
use std::fmt;

use crate::chain::ChainId;

/// An undirected, connected graph over the chains `0..order`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainGraph {
  name: String,
  /// Each chain's neighbours, ascending.
  adjacency: Vec<Vec<ChainId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
  Empty,
  UnknownChain { chain: u32, order: usize },
  SelfLoop(u32),
  NotSymmetric { from: u32, to: u32 },
  Disconnected,
}

impl fmt::Display for GraphError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Empty => f.write_str("a chain graph needs at least one chain"),
      Self::UnknownChain { chain, order } => {
        write!(f, "chain {chain} is not in a graph of {order} chains")
      },
      Self::SelfLoop(c) => write!(f, "chain {c} is adjacent to itself"),
      Self::NotSymmetric { from, to } => write!(f, "chain {from} is adjacent to {to} but not the reverse"),
      Self::Disconnected => f.write_str("the chain graph is not connected"),
    }
  }
}

impl std::error::Error for GraphError {}

/// Mainnet's ten chains until it forked to twenty (`digraph`'s
/// `petersenGraph`).
const PETERSEN: [[u32; 3]; 10] = [
  [2, 3, 5],
  [3, 4, 6],
  [0, 4, 7],
  [0, 1, 8],
  [1, 2, 9],
  [0, 6, 9],
  [1, 5, 7],
  [2, 6, 8],
  [3, 7, 9],
  [4, 5, 8],
];

/// Mainnet's and the development network's twenty chains: degree three,
/// diameter three (`digraph`'s `twentyChainGraph`).
const TWENTY: [[u32; 3]; 20] = [
  [5, 10, 15],
  [6, 11, 16],
  [7, 12, 17],
  [8, 13, 18],
  [9, 14, 19],
  [0, 7, 8],
  [1, 8, 9],
  [2, 5, 9],
  [3, 5, 6],
  [4, 6, 7],
  [0, 11, 19],
  [1, 10, 12],
  [2, 11, 13],
  [3, 12, 14],
  [4, 13, 15],
  [0, 14, 16],
  [1, 15, 17],
  [2, 16, 18],
  [3, 17, 19],
  [4, 10, 18],
];

/// Order 38, degree 3, diameter 4 (Alegre, Fiol and Yebra 1986), built
/// as `digraph`'s `d3k4` builds it: five copies of a seven-chain cluster
/// and the edges between them.
const D3K4: [[u32; 3]; 38] = [
  [1, 20, 27],
  [0, 2, 3],
  [1, 12, 33],
  [1, 4, 35],
  [3, 5, 6],
  [4, 9, 30],
  [4, 14, 21],
  [8, 27, 34],
  [7, 9, 10],
  [5, 8, 19],
  [8, 11, 36],
  [10, 12, 13],
  [2, 11, 16],
  [11, 21, 28],
  [6, 15, 34],
  [14, 16, 17],
  [12, 15, 26],
  [15, 18, 35],
  [17, 19, 20],
  [9, 18, 23],
  [0, 18, 28],
  [6, 13, 22],
  [21, 23, 24],
  [19, 22, 33],
  [22, 25, 37],
  [24, 26, 27],
  [16, 25, 30],
  [0, 7, 25],
  [13, 20, 29],
  [28, 30, 31],
  [5, 26, 29],
  [29, 32, 37],
  [31, 33, 34],
  [2, 23, 32],
  [7, 14, 32],
  [3, 17, 36],
  [10, 35, 37],
  [24, 31, 36],
];

/// Order 41, degree 4, diameter 3 (Allwright 1992), `digraph`'s `d4k3`.
const D4K3: [[u32; 4]; 41] = [
  [1, 5, 25, 37],
  [0, 2, 3, 4],
  [1, 19, 23, 30],
  [1, 12, 18, 24],
  [1, 13, 17, 35],
  [0, 6, 10, 34],
  [5, 7, 8, 9],
  [6, 24, 28, 38],
  [6, 17, 23, 29],
  [6, 18, 22, 30],
  [5, 11, 15, 31],
  [10, 12, 13, 14],
  [3, 11, 29, 33],
  [4, 11, 22, 28],
  [11, 23, 27, 38],
  [10, 16, 20, 37],
  [15, 17, 18, 19],
  [4, 8, 16, 32],
  [3, 9, 16, 27],
  [2, 16, 28, 33],
  [15, 21, 25, 34],
  [20, 22, 23, 24],
  [9, 13, 21, 36],
  [2, 8, 14, 21],
  [3, 7, 21, 32],
  [0, 20, 26, 31],
  [25, 27, 28, 29],
  [14, 18, 26, 35],
  [7, 13, 19, 26],
  [8, 12, 26, 36],
  [2, 9, 31, 40],
  [10, 25, 30, 32],
  [17, 24, 31, 39],
  [12, 19, 34, 40],
  [5, 20, 33, 35],
  [4, 27, 34, 39],
  [22, 29, 37, 40],
  [0, 15, 36, 38],
  [7, 14, 37, 39],
  [32, 35, 38, 40],
  [30, 33, 36, 39],
];

/// Order 98, degree 4, diameter 4 (Exoo), `digraph`'s `d4k4`: the graph
/// of `evm-development` and `evm-testnet`.
const D4K4: [[u32; 4]; 98] = [
  [31, 49, 65, 91],
  [30, 48, 64, 90],
  [33, 51, 67, 93],
  [32, 50, 66, 92],
  [35, 53, 69, 95],
  [34, 52, 68, 94],
  [37, 55, 57, 97],
  [36, 54, 56, 96],
  [39, 43, 59, 85],
  [38, 42, 58, 84],
  [41, 45, 61, 87],
  [40, 44, 60, 86],
  [29, 47, 63, 89],
  [28, 46, 62, 88],
  [35, 63, 73, 94],
  [34, 62, 72, 95],
  [37, 65, 75, 96],
  [36, 64, 74, 97],
  [39, 67, 77, 84],
  [38, 66, 76, 85],
  [41, 69, 79, 86],
  [40, 68, 78, 87],
  [29, 57, 81, 88],
  [28, 56, 80, 89],
  [31, 59, 83, 90],
  [30, 58, 82, 91],
  [33, 61, 71, 92],
  [32, 60, 70, 93],
  [13, 23, 49, 78],
  [12, 22, 48, 79],
  [1, 25, 51, 80],
  [0, 24, 50, 81],
  [3, 27, 53, 82],
  [2, 26, 52, 83],
  [5, 15, 55, 70],
  [4, 14, 54, 71],
  [7, 17, 43, 72],
  [6, 16, 42, 73],
  [9, 19, 45, 74],
  [8, 18, 44, 75],
  [11, 21, 47, 76],
  [10, 20, 46, 77],
  [9, 37, 61, 89],
  [8, 36, 60, 88],
  [11, 39, 63, 91],
  [10, 38, 62, 90],
  [13, 41, 65, 93],
  [12, 40, 64, 92],
  [1, 29, 67, 95],
  [0, 28, 66, 94],
  [3, 31, 69, 97],
  [2, 30, 68, 96],
  [5, 33, 57, 85],
  [4, 32, 56, 84],
  [7, 35, 59, 87],
  [6, 34, 58, 86],
  [7, 23, 53, 83],
  [6, 22, 52, 82],
  [9, 25, 55, 71],
  [8, 24, 54, 70],
  [11, 27, 43, 73],
  [10, 26, 42, 72],
  [13, 15, 45, 75],
  [12, 14, 44, 74],
  [1, 17, 47, 77],
  [0, 16, 46, 76],
  [3, 19, 49, 79],
  [2, 18, 48, 78],
  [5, 21, 51, 81],
  [4, 20, 50, 80],
  [27, 34, 59, 89],
  [26, 35, 58, 88],
  [15, 36, 61, 91],
  [14, 37, 60, 90],
  [17, 38, 63, 93],
  [16, 39, 62, 92],
  [19, 40, 65, 95],
  [18, 41, 64, 94],
  [21, 28, 67, 97],
  [20, 29, 66, 96],
  [23, 30, 69, 85],
  [22, 31, 68, 84],
  [25, 32, 57, 87],
  [24, 33, 56, 86],
  [9, 18, 53, 81],
  [8, 19, 52, 80],
  [11, 20, 55, 83],
  [10, 21, 54, 82],
  [13, 22, 43, 71],
  [12, 23, 42, 70],
  [1, 24, 45, 73],
  [0, 25, 44, 72],
  [3, 26, 47, 75],
  [2, 27, 46, 74],
  [5, 14, 49, 77],
  [4, 15, 48, 76],
  [7, 16, 51, 79],
  [6, 17, 50, 78],
];

/// Order 72, degree 5, diameter 3 (Exoo 1998), `digraph`'s `d5k3`.
const D5K3: [[u32; 5]; 72] = [
  [45, 51, 59, 62, 71],
  [46, 48, 52, 60, 63],
  [47, 49, 53, 61, 64],
  [36, 50, 54, 62, 65],
  [37, 51, 55, 63, 66],
  [38, 52, 56, 64, 67],
  [39, 53, 57, 65, 68],
  [40, 54, 58, 66, 69],
  [41, 55, 59, 67, 70],
  [42, 48, 56, 68, 71],
  [43, 49, 57, 60, 69],
  [44, 50, 58, 61, 70],
  [24, 32, 39, 42, 62],
  [25, 33, 40, 43, 63],
  [26, 34, 41, 44, 64],
  [27, 35, 42, 45, 65],
  [24, 28, 43, 46, 66],
  [25, 29, 44, 47, 67],
  [26, 30, 36, 45, 68],
  [27, 31, 37, 46, 69],
  [28, 32, 38, 47, 70],
  [29, 33, 36, 39, 71],
  [30, 34, 37, 40, 60],
  [31, 35, 38, 41, 61],
  [12, 16, 30, 61, 63],
  [13, 17, 31, 62, 64],
  [14, 18, 32, 63, 65],
  [15, 19, 33, 64, 66],
  [16, 20, 34, 65, 67],
  [17, 21, 35, 66, 68],
  [18, 22, 24, 67, 69],
  [19, 23, 25, 68, 70],
  [12, 20, 26, 69, 71],
  [13, 21, 27, 60, 70],
  [14, 22, 28, 61, 71],
  [15, 23, 29, 60, 62],
  [3, 18, 21, 49, 59],
  [4, 19, 22, 48, 50],
  [5, 20, 23, 49, 51],
  [6, 12, 21, 50, 52],
  [7, 13, 22, 51, 53],
  [8, 14, 23, 52, 54],
  [9, 12, 15, 53, 55],
  [10, 13, 16, 54, 56],
  [11, 14, 17, 55, 57],
  [0, 15, 18, 56, 58],
  [1, 16, 19, 57, 59],
  [2, 17, 20, 48, 58],
  [1, 9, 37, 47, 54],
  [2, 10, 36, 38, 55],
  [3, 11, 37, 39, 56],
  [0, 4, 38, 40, 57],
  [1, 5, 39, 41, 58],
  [2, 6, 40, 42, 59],
  [3, 7, 41, 43, 48],
  [4, 8, 42, 44, 49],
  [5, 9, 43, 45, 50],
  [6, 10, 44, 46, 51],
  [7, 11, 45, 47, 52],
  [0, 8, 36, 46, 53],
  [1, 10, 22, 33, 35],
  [2, 11, 23, 24, 34],
  [0, 3, 12, 25, 35],
  [1, 4, 13, 24, 26],
  [2, 5, 14, 25, 27],
  [3, 6, 15, 26, 28],
  [4, 7, 16, 27, 29],
  [5, 8, 17, 28, 30],
  [6, 9, 18, 29, 31],
  [7, 10, 19, 30, 32],
  [8, 11, 20, 31, 33],
  [0, 9, 21, 32, 34],
];

/// Order 212, degree 5, diameter 4, `digraph`'s `d5k4`.
const D5K4: [[u32; 5]; 212] = [
  [67, 104, 145, 163, 189],
  [68, 105, 146, 164, 190],
  [53, 69, 147, 165, 191],
  [54, 70, 148, 166, 192],
  [55, 71, 149, 167, 193],
  [56, 72, 150, 168, 194],
  [57, 73, 151, 169, 195],
  [58, 74, 152, 170, 196],
  [59, 75, 153, 171, 197],
  [60, 76, 154, 172, 198],
  [61, 77, 155, 173, 199],
  [62, 78, 156, 174, 200],
  [63, 79, 157, 175, 201],
  [64, 80, 158, 176, 202],
  [65, 81, 106, 177, 203],
  [66, 82, 107, 178, 204],
  [67, 83, 108, 179, 205],
  [68, 84, 109, 180, 206],
  [69, 85, 110, 181, 207],
  [70, 86, 111, 182, 208],
  [71, 87, 112, 183, 209],
  [72, 88, 113, 184, 210],
  [73, 89, 114, 185, 211],
  [74, 90, 115, 159, 186],
  [75, 91, 116, 160, 187],
  [76, 92, 117, 161, 188],
  [77, 93, 118, 162, 189],
  [78, 94, 119, 163, 190],
  [79, 95, 120, 164, 191],
  [80, 96, 121, 165, 192],
  [81, 97, 122, 166, 193],
  [82, 98, 123, 167, 194],
  [83, 99, 124, 168, 195],
  [84, 100, 125, 169, 196],
  [85, 101, 126, 170, 197],
  [86, 102, 127, 171, 198],
  [87, 103, 128, 172, 199],
  [88, 104, 129, 173, 200],
  [89, 105, 130, 174, 201],
  [53, 90, 131, 175, 202],
  [54, 91, 132, 176, 203],
  [55, 92, 133, 177, 204],
  [56, 93, 134, 178, 205],
  [57, 94, 135, 179, 206],
  [58, 95, 136, 180, 207],
  [59, 96, 137, 181, 208],
  [60, 97, 138, 182, 209],
  [61, 98, 139, 183, 210],
  [62, 99, 140, 184, 211],
  [63, 100, 141, 159, 185],
  [64, 101, 142, 160, 186],
  [65, 102, 143, 161, 187],
  [66, 103, 144, 162, 188],
  [2, 39, 111, 117, 178],
  [3, 40, 112, 118, 179],
  [4, 41, 113, 119, 180],
  [5, 42, 114, 120, 181],
  [6, 43, 115, 121, 182],
  [7, 44, 116, 122, 183],
  [8, 45, 117, 123, 184],
  [9, 46, 118, 124, 185],
  [10, 47, 119, 125, 186],
  [11, 48, 120, 126, 187],
  [12, 49, 121, 127, 188],
  [13, 50, 122, 128, 189],
  [14, 51, 123, 129, 190],
  [15, 52, 124, 130, 191],
  [0, 16, 125, 131, 192],
  [1, 17, 126, 132, 193],
  [2, 18, 127, 133, 194],
  [3, 19, 128, 134, 195],
  [4, 20, 129, 135, 196],
  [5, 21, 130, 136, 197],
  [6, 22, 131, 137, 198],
  [7, 23, 132, 138, 199],
  [8, 24, 133, 139, 200],
  [9, 25, 134, 140, 201],
  [10, 26, 135, 141, 202],
  [11, 27, 136, 142, 203],
  [12, 28, 137, 143, 204],
  [13, 29, 138, 144, 205],
  [14, 30, 139, 145, 206],
  [15, 31, 140, 146, 207],
  [16, 32, 141, 147, 208],
  [17, 33, 142, 148, 209],
  [18, 34, 143, 149, 210],
  [19, 35, 144, 150, 211],
  [20, 36, 145, 151, 159],
  [21, 37, 146, 152, 160],
  [22, 38, 147, 153, 161],
  [23, 39, 148, 154, 162],
  [24, 40, 149, 155, 163],
  [25, 41, 150, 156, 164],
  [26, 42, 151, 157, 165],
  [27, 43, 152, 158, 166],
  [28, 44, 106, 153, 167],
  [29, 45, 107, 154, 168],
  [30, 46, 108, 155, 169],
  [31, 47, 109, 156, 170],
  [32, 48, 110, 157, 171],
  [33, 49, 111, 158, 172],
  [34, 50, 106, 112, 173],
  [35, 51, 107, 113, 174],
  [36, 52, 108, 114, 175],
  [0, 37, 109, 115, 176],
  [1, 38, 110, 116, 177],
  [14, 95, 101, 188, 195],
  [15, 96, 102, 189, 196],
  [16, 97, 103, 190, 197],
  [17, 98, 104, 191, 198],
  [18, 99, 105, 192, 199],
  [19, 53, 100, 193, 200],
  [20, 54, 101, 194, 201],
  [21, 55, 102, 195, 202],
  [22, 56, 103, 196, 203],
  [23, 57, 104, 197, 204],
  [24, 58, 105, 198, 205],
  [25, 53, 59, 199, 206],
  [26, 54, 60, 200, 207],
  [27, 55, 61, 201, 208],
  [28, 56, 62, 202, 209],
  [29, 57, 63, 203, 210],
  [30, 58, 64, 204, 211],
  [31, 59, 65, 159, 205],
  [32, 60, 66, 160, 206],
  [33, 61, 67, 161, 207],
  [34, 62, 68, 162, 208],
  [35, 63, 69, 163, 209],
  [36, 64, 70, 164, 210],
  [37, 65, 71, 165, 211],
  [38, 66, 72, 159, 166],
  [39, 67, 73, 160, 167],
  [40, 68, 74, 161, 168],
  [41, 69, 75, 162, 169],
  [42, 70, 76, 163, 170],
  [43, 71, 77, 164, 171],
  [44, 72, 78, 165, 172],
  [45, 73, 79, 166, 173],
  [46, 74, 80, 167, 174],
  [47, 75, 81, 168, 175],
  [48, 76, 82, 169, 176],
  [49, 77, 83, 170, 177],
  [50, 78, 84, 171, 178],
  [51, 79, 85, 172, 179],
  [52, 80, 86, 173, 180],
  [0, 81, 87, 174, 181],
  [1, 82, 88, 175, 182],
  [2, 83, 89, 176, 183],
  [3, 84, 90, 177, 184],
  [4, 85, 91, 178, 185],
  [5, 86, 92, 179, 186],
  [6, 87, 93, 180, 187],
  [7, 88, 94, 181, 188],
  [8, 89, 95, 182, 189],
  [9, 90, 96, 183, 190],
  [10, 91, 97, 184, 191],
  [11, 92, 98, 185, 192],
  [12, 93, 99, 186, 193],
  [13, 94, 100, 187, 194],
  [23, 49, 87, 123, 130],
  [24, 50, 88, 124, 131],
  [25, 51, 89, 125, 132],
  [26, 52, 90, 126, 133],
  [0, 27, 91, 127, 134],
  [1, 28, 92, 128, 135],
  [2, 29, 93, 129, 136],
  [3, 30, 94, 130, 137],
  [4, 31, 95, 131, 138],
  [5, 32, 96, 132, 139],
  [6, 33, 97, 133, 140],
  [7, 34, 98, 134, 141],
  [8, 35, 99, 135, 142],
  [9, 36, 100, 136, 143],
  [10, 37, 101, 137, 144],
  [11, 38, 102, 138, 145],
  [12, 39, 103, 139, 146],
  [13, 40, 104, 140, 147],
  [14, 41, 105, 141, 148],
  [15, 42, 53, 142, 149],
  [16, 43, 54, 143, 150],
  [17, 44, 55, 144, 151],
  [18, 45, 56, 145, 152],
  [19, 46, 57, 146, 153],
  [20, 47, 58, 147, 154],
  [21, 48, 59, 148, 155],
  [22, 49, 60, 149, 156],
  [23, 50, 61, 150, 157],
  [24, 51, 62, 151, 158],
  [25, 52, 63, 106, 152],
  [0, 26, 64, 107, 153],
  [1, 27, 65, 108, 154],
  [2, 28, 66, 109, 155],
  [3, 29, 67, 110, 156],
  [4, 30, 68, 111, 157],
  [5, 31, 69, 112, 158],
  [6, 32, 70, 106, 113],
  [7, 33, 71, 107, 114],
  [8, 34, 72, 108, 115],
  [9, 35, 73, 109, 116],
  [10, 36, 74, 110, 117],
  [11, 37, 75, 111, 118],
  [12, 38, 76, 112, 119],
  [13, 39, 77, 113, 120],
  [14, 40, 78, 114, 121],
  [15, 41, 79, 115, 122],
  [16, 42, 80, 116, 123],
  [17, 43, 81, 117, 124],
  [18, 44, 82, 118, 125],
  [19, 45, 83, 119, 126],
  [20, 46, 84, 120, 127],
  [21, 47, 85, 121, 128],
  [22, 48, 86, 122, 129],
];

impl ChainGraph {
  /// A graph from each chain's neighbours, chain `i` being `adjacency[i]`.
  ///
  /// # Errors
  ///
  /// No chains, a neighbour outside the graph, a chain adjacent to itself,
  /// an edge in one direction only, or chains that cannot reach each other.
  pub fn new(name: impl Into<String>, adjacency: &[Vec<u32>]) -> Result<Self, GraphError> {
    let order = adjacency.len();
    if order == 0 {
      return Err(GraphError::Empty);
    }
    let mut lists = Vec::with_capacity(order);
    for (c, neighbours) in adjacency.iter().enumerate() {
      let c = u32::try_from(c).map_err(|_| GraphError::UnknownChain { chain: u32::MAX, order })?;
      let mut list: Vec<ChainId> = neighbours.iter().copied().map(ChainId).collect();
      list.sort_unstable();
      list.dedup();
      for &n in &list {
        if n.index() >= order {
          return Err(GraphError::UnknownChain { chain: n.0, order });
        }
        if n.0 == c {
          return Err(GraphError::SelfLoop(c));
        }
        if !adjacency[n.index()].contains(&c) {
          return Err(GraphError::NotSymmetric { from: c, to: n.0 });
        }
      }
      lists.push(list);
    }
    let graph = Self {
      name: name.into(),
      adjacency: lists,
    };
    let reachable = graph.distances(ChainId(0));
    if reachable.iter().any(Option::is_none) {
      return Err(GraphError::Disconnected);
    }
    Ok(graph)
  }

  fn known<const DEGREE: usize>(name: &str, adjacency: &[[u32; DEGREE]]) -> Self {
    Self {
      name: name.to_owned(),
      adjacency: adjacency
        .iter()
        .map(|n| n.iter().copied().map(ChainId).collect())
        .collect(),
    }
  }

  #[must_use]
  pub fn singleton() -> Self {
    Self {
      name: "singleton".to_owned(),
      adjacency: vec![Vec::new()],
    }
  }

  #[must_use]
  pub fn pair() -> Self {
    Self {
      name: "pair".to_owned(),
      adjacency: vec![vec![ChainId(1)], vec![ChainId(0)]],
    }
  }

  #[must_use]
  pub fn triangle() -> Self {
    Self {
      name: "triangle".to_owned(),
      adjacency: vec![
        vec![ChainId(1), ChainId(2)],
        vec![ChainId(0), ChainId(2)],
        vec![ChainId(0), ChainId(1)],
      ],
    }
  }

  #[must_use]
  pub fn petersen() -> Self {
    Self::known("petersen", &PETERSEN)
  }

  #[must_use]
  pub fn twenty() -> Self {
    Self::known("twenty", &TWENTY)
  }

  #[must_use]
  pub fn d3k4() -> Self {
    Self::known("d3k4", &D3K4)
  }

  #[must_use]
  pub fn d4k3() -> Self {
    Self::known("d4k3", &D4K3)
  }

  #[must_use]
  pub fn d4k4() -> Self {
    Self::known("d4k4", &D4K4)
  }

  #[must_use]
  pub fn d5k3() -> Self {
    Self::known("d5k3", &D5K3)
  }

  #[must_use]
  pub fn d5k4() -> Self {
    Self::known("d5k4", &D5K4)
  }

  /// A known graph by Chainweb's name for it.
  #[must_use]
  pub fn by_name(name: &str) -> Option<Self> {
    match name {
      "singleton" => Some(Self::singleton()),
      "pair" => Some(Self::pair()),
      "triangle" => Some(Self::triangle()),
      "petersen" => Some(Self::petersen()),
      "twenty" => Some(Self::twenty()),
      "d3k4" => Some(Self::d3k4()),
      "d4k3" => Some(Self::d4k3()),
      "d4k4" => Some(Self::d4k4()),
      "d5k3" => Some(Self::d5k3()),
      "d5k4" => Some(Self::d5k4()),
      _ => None,
    }
  }

  /// The known graph over `order` chains.
  #[must_use]
  pub fn of_order(order: u32) -> Option<Self> {
    match order {
      1 => Some(Self::singleton()),
      2 => Some(Self::pair()),
      3 => Some(Self::triangle()),
      10 => Some(Self::petersen()),
      20 => Some(Self::twenty()),
      38 => Some(Self::d3k4()),
      41 => Some(Self::d4k3()),
      72 => Some(Self::d5k3()),
      98 => Some(Self::d4k4()),
      212 => Some(Self::d5k4()),
      _ => None,
    }
  }

  /// A known graph by its name or its number of chains, as `--chains`
  /// takes it.
  #[must_use]
  pub fn parse(spec: &str) -> Option<Self> {
    match spec.parse::<u32>() {
      Ok(order) => Self::of_order(order),
      Err(_) => Self::by_name(spec),
    }
  }

  #[must_use]
  pub fn name(&self) -> &str {
    &self.name
  }

  /// The number of chains.
  #[must_use]
  pub fn order(&self) -> u32 {
    u32::try_from(self.adjacency.len()).unwrap_or(u32::MAX)
  }

  pub fn chains(&self) -> impl Iterator<Item = ChainId> + '_ {
    (0..self.adjacency.len()).filter_map(|c| u32::try_from(c).ok().map(ChainId))
  }

  #[must_use]
  pub fn contains(&self, chain: ChainId) -> bool {
    chain.index() < self.adjacency.len()
  }

  /// The chain's neighbours, ascending: the order of the adjacent parent
  /// hashes in its block headers.
  #[must_use]
  pub fn adjacent(&self, chain: ChainId) -> &[ChainId] {
    self.adjacency.get(chain.index()).map_or(&[], Vec::as_slice)
  }

  /// Each chain's distance from `from`, `None` when unreachable.
  fn distances(&self, from: ChainId) -> Vec<Option<usize>> {
    self.search(from).into_iter().map(|p| p.map(|(d, _)| d)).collect()
  }

  /// Breadth-first from `from`, each chain's distance and predecessor;
  /// neighbours are visited in ascending order, so paths are deterministic.
  fn search(&self, from: ChainId) -> Vec<Option<(usize, ChainId)>> {
    let mut seen = vec![None; self.adjacency.len()];
    if !self.contains(from) {
      return seen;
    }
    seen[from.index()] = Some((0, from));
    let mut queue = VecDeque::from([from]);
    while let Some(c) = queue.pop_front() {
      let d = seen[c.index()].map_or(0, |(d, _)| d);
      for &n in self.adjacent(c) {
        if seen[n.index()].is_none() {
          seen[n.index()] = Some((d + 1, c));
          queue.push_back(n);
        }
      }
    }
    seen
  }

  /// The chains a shortest path from `from` visits after it, ending with
  /// `to`; empty when they are the same chain.
  #[must_use]
  pub fn shortest_path(&self, from: ChainId, to: ChainId) -> Option<Vec<ChainId>> {
    let seen = self.search(to);
    seen.get(from.index()).copied().flatten()?;
    let mut path = Vec::new();
    let mut c = from;
    while c != to {
      let (_, next) = seen[c.index()]?;
      path.push(next);
      c = next;
    }
    Some(path)
  }

  #[must_use]
  pub fn distance(&self, from: ChainId, to: ChainId) -> Option<u32> {
    self
      .distances(from)
      .get(to.index())
      .copied()
      .flatten()
      .and_then(|d| u32::try_from(d).ok())
  }

  #[must_use]
  pub fn diameter(&self) -> u32 {
    let longest = self
      .chains()
      .flat_map(|c| self.distances(c))
      .map(Option::unwrap_or_default)
      .max()
      .unwrap_or_default();
    u32::try_from(longest).unwrap_or(u32::MAX)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn known_graphs_are_regular_symmetric_and_have_their_diameters() {
    for (graph, order, degree, diameter) in [
      (ChainGraph::singleton(), 1, 0, 0),
      (ChainGraph::pair(), 2, 1, 1),
      (ChainGraph::triangle(), 3, 2, 1),
      (ChainGraph::petersen(), 10, 3, 2),
      (ChainGraph::twenty(), 20, 3, 3),
      (ChainGraph::d3k4(), 38, 3, 4),
      (ChainGraph::d4k3(), 41, 4, 3),
      (ChainGraph::d4k4(), 98, 4, 4),
      (ChainGraph::d5k3(), 72, 5, 3),
      (ChainGraph::d5k4(), 212, 5, 4),
    ] {
      let adjacency: Vec<Vec<u32>> = graph
        .chains()
        .map(|c| graph.adjacent(c).iter().map(|n| n.0).collect())
        .collect();
      assert_eq!(ChainGraph::new(graph.name(), &adjacency), Ok(graph.clone()));
      assert_eq!(graph.order(), order, "{}", graph.name());
      assert!(
        graph.chains().all(|c| graph.adjacent(c).len() == degree),
        "{}",
        graph.name()
      );
      assert_eq!(graph.diameter(), diameter, "{}", graph.name());
    }
  }

  #[test]
  fn known_graphs_resolve_by_name_and_order() {
    for name in ["d3k4", "d4k3", "d4k4", "d5k3", "d5k4"] {
      let g = ChainGraph::by_name(name).expect("known");
      assert_eq!(g.name(), name);
      assert_eq!(ChainGraph::of_order(g.order()), Some(g.clone()));
      assert_eq!(ChainGraph::parse(name), Some(g));
    }
    // `digraph`'s d4k4 as Chainweb lists chain 0's and chain 97's
    // neighbours.
    let g = ChainGraph::d4k4();
    let ids = |c: u32| g.adjacent(ChainId(c)).iter().map(|n| n.0).collect::<Vec<_>>();
    assert_eq!(ids(0), [31, 49, 65, 91]);
    assert_eq!(ids(20), [41, 69, 79, 86]);
    assert_eq!(ids(97), [6, 17, 50, 78]);
  }

  #[test]
  fn shortest_paths_step_through_adjacent_chains() {
    let g = ChainGraph::twenty();
    assert_eq!(g.shortest_path(ChainId(0), ChainId(0)), Some(vec![]));
    assert_eq!(g.shortest_path(ChainId(0), ChainId(5)), Some(vec![ChainId(5)]));
    for from in g.chains() {
      for to in g.chains() {
        let path = g.shortest_path(from, to).expect("connected");
        assert_eq!(u32::try_from(path.len()).ok(), g.distance(from, to));
        let mut at = from;
        for next in path {
          assert!(g.adjacent(at).contains(&next), "{at} -> {next}");
          at = next;
        }
        assert_eq!(at, to);
      }
    }
  }

  #[test]
  fn invalid_graphs_are_rejected() {
    assert_eq!(ChainGraph::new("x", &[]), Err(GraphError::Empty));
    assert_eq!(
      ChainGraph::new("x", &[vec![1], vec![]]),
      Err(GraphError::NotSymmetric { from: 0, to: 1 })
    );
    assert_eq!(ChainGraph::new("x", &[vec![0]]), Err(GraphError::SelfLoop(0)));
    assert_eq!(
      ChainGraph::new("x", &[vec![2], vec![]]),
      Err(GraphError::UnknownChain { chain: 2, order: 2 })
    );
    assert_eq!(ChainGraph::new("x", &[vec![], vec![]]), Err(GraphError::Disconnected));
  }
}
