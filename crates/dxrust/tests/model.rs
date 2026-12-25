//! 3Dモデルの読み込み、作成、複製、保存の試験。
//!
//! 期待値は、原典の`DxModel.cpp`の処理と、`docs/differences.md`の仕様から決めた。
//! MV1の内容の試験は、`dxrust-model`にある。

#![cfg(windows)]

mod common;

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

use common::{
    TempDir,
    graph::{Rgba, base_image, rgba},
};
use dxrust::{
    BaseImage,
    ColorData,
    ColorF,
    ColorU8,
    CompressedFormat,
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    Graph,
    GraphicsError,
    HandleType,
    ImageError,
    ImageFileError,
    LoadModelOptions,
    MaterialParam,
    Model,
    ModelError,
    ModelVertex,
    Rect,
    SaveMv1Options,
    SaveMv1Type,
    Stream,
    StreamFunction,
    TextureFormat,
    TextureImage,
    Vector,
    get_color,
    math::RotationOrder,
    testing::{model_data, model_textures, read_back_compressed_graph, read_back_graph_surface},
};
use dxrust_model::{
    AddressMode,
    Anim,
    AnimKeySet,
    AnimKeys,
    AnimSet,
    AnimTarget,
    AnimTimes,
    FilterMode,
    LayerBlendType,
    Material,
    MaterialLayer,
    MeshCulling,
    ModelData,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
    Texture,
    load_mv1,
    save_mv1,
};

const WHITE: Rgba = [255; 4];

fn init() -> Dx {
    common::builder().init().unwrap()
}

fn defaults() -> LoadModelOptions {
    LoadModelOptions::default()
}

/// 精度を下げずに保存する設定。
fn lossless() -> SaveMv1Options {
    SaveMv1Options {
        normal_8bit: false,
        position_16bit: false,
        anim_16bit: false,
        ..Default::default()
    }
}

fn texture(color: Option<&str>, alpha: Option<&str>) -> Texture {
    Texture {
        name: "模様".to_owned(),
        color_file_path: color.map(str::to_owned),
        alpha_file_path: alpha.map(str::to_owned),
        bump_image_next_pixel_length: None,
        address_mode_u: AddressMode::Wrap,
        address_mode_v: AddressMode::Wrap,
        filter_mode: FilterMode::Bilinear,
        reverse: false,
        bmp32_all_zero_alpha_to_xrgb8: false,
        scale: [1.0, 1.0],
    }
}

/// 三角形が1つの、`frame`という名前のフレームを持つモデル。
fn source(frame: &str, textures: Vec<Texture>) -> SourceModel {
    let positions = [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0)];
    let mesh = SourceMesh {
        positions: positions
            .map(|(x, y)| Vector::new(x, y, 0.0).into())
            .to_vec(),
        faces: vec![SourceFace {
            material: 0,
            corners: [0, 1, 2]
                .map(|position| SourceCorner {
                    position,
                    ..Default::default()
                })
                .to_vec(),
        }],
        ..Default::default()
    };
    SourceModel {
        frames: vec![SourceFrame {
            name: frame.to_owned(),
            meshes: vec![mesh],
            ..Default::default()
        }],
        materials: vec![Material::default()],
        textures,
        ..Default::default()
    }
}

fn mv1(source: SourceModel) -> Vec<u8> {
    save_mv1(&source.build(&defaults()).unwrap(), None, &lossless()).unwrap()
}

/// 1つの最上位のフレームを、x軸の方向に動かすアニメーション。
fn anim_set() -> AnimSet {
    AnimSet {
        name: "歩く".to_owned(),
        max_time: 10.0,
        anims: vec![Anim {
            frame: 0,
            max_time: 10.0,
            rotate_order: RotationOrder::Xyz,
            key_sets: vec![AnimKeySet {
                target: AnimTarget::TranslateX,
                times: AnimTimes::Keys(vec![0.0, 10.0]),
                keys: AnimKeys::Linear(vec![1.0, 5.0]),
            }],
        }],
        ..Default::default()
    }
}

/// モデルと画像を置くフォルダー。
struct Files {
    dx: Dx,
    dir: TempDir,
}

impl Files {
    fn new(dx: Dx) -> Self {
        Self {
            dx,
            dir: TempDir::new(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.0.join(name)
    }

    /// 画素の形式を保つDDSとして保存する。拡張子は、読み込む形式に関係しない。
    fn image(&self, name: &str, color_data: ColorData, width: u32, pixels: &[Rgba]) {
        let image = base_image(color_data, width, pixels);
        self.dx
            .save_base_image_to_dds(self.path(name), &image)
            .unwrap();
    }

    /// アルファのない、灰色の画像を保存する。
    fn gray(&self, name: &str, width: u32, levels: &[u8]) {
        let pixels: Vec<_> = levels.iter().map(|&v| [v, v, v, 255]).collect();
        self.image(name, ColorData::XRGB8, width, &pixels);
    }

    fn try_load(&self, texture: Texture) -> Result<(Model, Option<Graph>), Error> {
        let path = self.dir.write("model.mv1", mv1(source("f", vec![texture])));
        let model = self.dx.load_model(path)?;
        let graph = model_textures(&self.dx, &model)?.remove(0);
        Ok((model, graph))
    }

    /// テクスチャを1つ持つモデルを読み込み、その画像を返す。
    fn load(&self, texture: Texture) -> Option<Graph> {
        self.try_load(texture).unwrap().1
    }

    /// テクスチャを1つ持つモデルを読み込み、その画像の幅と画素を返す。
    fn pixels(&self, texture: Texture) -> (u32, Vec<Rgba>) {
        pixels(&self.dx, &self.load(texture).unwrap(), 0)
    }
}

fn pixels(dx: &Dx, graph: &Graph, mip_map: u32) -> (u32, Vec<Rgba>) {
    let image = read_back_graph_surface(dx, graph, 0, mip_map).unwrap();
    let pixels = (0..image.height() as i32)
        .flat_map(|y| (0..image.width() as i32).map(move |x| (x, y)))
        .map(|(x, y)| rgba(image.get_pixel(x, y).unwrap()))
        .collect();
    (image.width(), pixels)
}

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

fn handle_nums(dx: &Dx) -> (usize, usize) {
    (
        dx.handle_num(HandleType::Model),
        dx.handle_num(HandleType::Graph),
    )
}

#[test]
fn ファイルを読み込む() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let mut model = source("腕", vec![]);
    model.anim_sets = vec![anim_set()];
    let file_image = mv1(model);
    // 形式は、拡張子ではなく内容で決まる。名前は、最後の拡張子だけを除く。
    for (name, expected) in [("人.v2.mv1", "人.v2"), ("人.x", "人"), ("人", "人")] {
        let path = files.dir.write(name, &file_image);
        let model = dx.load_model(&path).unwrap();
        let data = model_data(dx, &model).unwrap();
        assert_eq!(data.name(), expected);
        assert_eq!(data, load_mv1(&file_image, expected, &defaults()).unwrap());
        assert_eq!(data.frames()[0].name, "腕");
        assert_eq!(handle_nums(dx), (1, 0));
    }
    assert_eq!(handle_nums(dx), (0, 0));
}

#[test]
fn 読み込みの設定を適用する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let mut model = source("f", vec![]);
    model.frames[0].scale = Vector::new(2.0, 3.0, 4.0);
    let file_image = mv1(model);
    let path = files.dir.write("a.mv1", &file_image);
    let scale = |model| model_data(dx, &model).unwrap().frames()[0].scale;
    let options = LoadModelOptions {
        ignore_scaling: true,
        ..defaults()
    };
    let one = Vector::new(1.0, 1.0, 1.0);

    assert_eq!(
        scale(dx.load_model(&path).unwrap()),
        Vector::new(2.0, 3.0, 4.0)
    );
    let model = dx.load_model_with_options(&path, &options).unwrap();
    assert_eq!(scale(model), one);
    let model = dx
        .load_model_from_mem(&file_image, |_| None, &options)
        .unwrap();
    assert_eq!(scale(model), one);
}

#[test]
fn 読み込めないファイルはエラーにする() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    assert!(matches!(
        dx.load_model(files.path("ない.mv1")),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    let error = |data: &[u8]| {
        let path = files.dir.write("a.mv1", data);
        let from_file = dx.load_model(path).unwrap_err();
        let from_mem = dx
            .load_model_from_mem(data, |_| panic!("呼ばない"), &defaults())
            .unwrap_err();
        assert_eq!(from_file, from_mem);
        from_file
    };
    assert_eq!(error(b""), Error::Model(ModelError::UnknownFormat));
    assert_eq!(
        error(b"Kaydara FBX Binary  \0\x1a\0"),
        Error::Model(ModelError::UnknownFormat)
    );
    let mut file_image = mv1(source("f", vec![]));
    file_image.truncate(file_image.len() / 2);
    assert!(matches!(
        error(&file_image),
        Error::Model(ModelError::Corrupted { .. })
    ));
    assert_eq!(handle_nums(dx), (0, 0));
}

#[test]
fn 範囲外の設定と描画を使わない設定はエラーにする() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let file_image = mv1(source("f", vec![]));
    let path = dir.write("a.mv1", &file_image);
    let results = |dx: &Dx, options: &LoadModelOptions| {
        [
            dx.load_model_with_options(&path, options),
            dx.load_model_from_mem(&file_image, |_| None, options),
            dx.create_simple_model(&[], &[], &param(), None, options),
        ]
        .map(|result| result.map(|_| ()))
    };

    let dx = init();
    let options = LoadModelOptions {
        triangle_list_use_max_bone_num: 7,
        ..defaults()
    };
    for result in results(&dx, &options) {
        assert!(matches!(
            result,
            Err(Error::Core(CoreError::InvalidArgument {
                name: "triangle_list_use_max_bone_num",
                ..
            }))
        ));
    }
    dx.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    for result in results(&dx, &defaults()) {
        assert_eq!(result, Err(Error::Graphics(GraphicsError::Disabled)));
    }
}

#[test]
fn テクスチャをモデルのフォルダーから読み込む() {
    let _lock = common::lock();
    let files = Files::new(init());
    fs::create_dir(files.path("tex")).unwrap();
    let image: Vec<Rgba> = (0..6).map(|i| [i * 40, 255 - i, i, 10 + i * 9]).collect();
    files.image("tex/a.png", ColorData::ARGB8, 3, &image);
    assert_eq!(
        files.pixels(texture(Some(r"tex\a.png"), None)),
        (3, image.clone())
    );
    // フルパスは、そのまま使う。
    let path = files.path("tex/a.png");
    let color = texture(Some(path.to_str().unwrap()), None);
    assert_eq!(files.pixels(color), (3, image.clone()));

    // モデルを相対パスで指定しても、モデルのフォルダーから探す。
    let file = mv1(source("f", vec![texture(Some(r"tex\a.png"), None)]));
    files.dir.write("relative.mv1", &file);
    let folder = std::env::current_dir().unwrap();
    std::env::set_current_dir(files.path("")).unwrap();
    let model = files.dx.load_model("relative.mv1");
    std::env::set_current_dir(folder).unwrap();
    let graphs = model_textures(&files.dx, &model.unwrap()).unwrap();
    assert_eq!(
        pixels(&files.dx, graphs[0].as_ref().unwrap(), 0),
        (3, image)
    );
}

#[test]
fn 透過色を使わずミップマップを作る() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let row = |[a, b, c, d]: [u8; 4]| [a, b, c, d].map(|v| [v, 0, 0, 255]);
    let image = [row([0, 0, 200, 200]), row([0, 0, 200, 200])].concat();
    files.image("a.png", ColorData::XRGB8, 4, &image);
    let graph = files.load(texture(Some("a.png"), None)).unwrap();
    // 既定の透過色の黒も、不透明のままにする。
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(3));
    assert_eq!(pixels(dx, &graph, 0), (4, image));
    assert_eq!(
        pixels(dx, &graph, 1),
        (2, vec![[0, 0, 0, 255], [200, 0, 0, 255]])
    );
    assert_eq!(pixels(dx, &graph, 2), (1, vec![[100, 0, 0, 255]]));
}

#[test]
fn 圧縮形式とファイルのミップマップを保つ() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let data: Vec<u8> = (0..16).collect();
    let image = TextureImage::new(format, 8, 4, 1, false, data.clone()).unwrap();
    dx.save_texture_image_to_dds(files.path("a.dds"), &image)
        .unwrap();
    let graph = files.load(texture(Some("a.dds"), None)).unwrap();
    assert_eq!(dx.graph_texture_format(&graph), Ok(format));
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(1));
    assert_eq!(read_back_compressed_graph(dx, &graph, 0, 0).unwrap(), data);

    let format = ColorData::ARGB8.into();
    let data = [[1; 32].as_slice(), &[2; 8]].concat();
    let image = TextureImage::new(format, 4, 2, 2, false, data).unwrap();
    dx.save_texture_image_to_dds(files.path("b.dds"), &image)
        .unwrap();
    let graph = files.load(texture(Some("b.dds"), None)).unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(2));
    assert_eq!(pixels(dx, &graph, 1), (2, vec![[2; 4]; 2]));
}

#[test]
fn 画像がなければ白い画像を使いログに記録する() {
    let _lock = common::lock();
    let log = TempDir::new();
    let dx = common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&log.0)
        .init()
        .unwrap();
    let files = Files::new(dx);
    let white = (8, vec![WHITE; 64]);
    assert_eq!(files.pixels(texture(Some("ない.png"), None)), white);
    // ファイルの名前に使えない文字を含む名前と、フォルダーも、開けないファイルとして扱う。
    for name in ["a|b.png", "."] {
        assert_eq!(files.pixels(texture(Some(name), None)), white, "{name:?}");
    }
    assert_eq!(files.pixels(texture(None, Some("ない2.png"))), white);
    // 色の画像があるときのアルファの代わりは、不透明にする。
    files.image("c.png", ColorData::ARGB8, 1, &[[1, 2, 3, 4]]);
    assert_eq!(
        files.pixels(texture(Some("c.png"), Some("ない3.png"))),
        (8, vec![[1, 2, 3, 255]; 64])
    );
    files.dir.write("d.png", b"abc");
    assert!(files.try_load(texture(Some("d.png"), None)).is_err());

    let text = fs::read(log.0.join("Log.txt")).unwrap();
    let text = String::from_utf8_lossy(&text);
    for name in ["`ない.png`", "`ない2.png`", "`ない3.png`"] {
        let line = format!("モデルのテクスチャの画像{name}がないため、白い画像を使います");
        assert_eq!(text.matches(&line).count(), 1, "{text}");
    }
    let line = "モデルのテクスチャ「模様」を読み込めません: ";
    assert_eq!(text.matches(line).count(), 1, "{text}");
}

#[test]
fn bmpがなければbinを探す() {
    let _lock = common::lock();
    let files = Files::new(init());
    files.gray("a.bin", 1, &[10]);
    assert_eq!(
        files.pixels(texture(Some("a.BMP"), None)),
        (1, vec![[10, 10, 10, 255]])
    );
    files.gray("a.bmp", 1, &[20]);
    assert_eq!(
        files.pixels(texture(Some("a.BMP"), None)),
        (1, vec![[20, 20, 20, 255]])
    );
    // ほかの拡張子と、アルファの画像では探さない。
    files.gray("b.bin", 1, &[10]);
    assert_eq!(files.pixels(texture(Some("b.png"), None)).0, 8);
    assert_eq!(
        files.pixels(texture(Some("a.bmp"), Some("b.bmp"))),
        (8, vec![[20, 20, 20, 255]; 64])
    );
}

#[test]
fn アルファの画像を読み込む() {
    let _lock = common::lock();
    let files = Files::new(init());
    let image = [[10, 20, 30, 40], [50, 60, 70, 80]];
    let with_alpha = |a: [u8; 2]| vec![[10, 20, 30, a[0]], [50, 60, 70, a[1]]];
    files.image("c.png", ColorData::ARGB8, 2, &image);
    let red = |a, b| [[a, 1, 2, 3], [b, 4, 5, 6]];
    files.image("mask.png", ColorData::ARGB8, 2, &red(100, 200));
    // 赤の成分をアルファにする。
    assert_eq!(
        files.pixels(texture(Some("c.png"), Some("mask.png"))),
        (2, with_alpha([100, 200]))
    );
    // 色の画像がなければ、白にする。
    assert_eq!(
        files.pixels(texture(None, Some("mask.png"))),
        (2, vec![[255, 255, 255, 100], [255, 255, 255, 200]])
    );
    // アルファの画像の名前がなければ、`_a`を付けた名前を探す。
    files.image("c_a.png", ColorData::ARGB8, 2, &red(7, 9));
    assert_eq!(
        files.pixels(texture(Some("c.png"), None)),
        (2, with_alpha([7, 9]))
    );
    assert_eq!(
        files.pixels(texture(Some("c.png"), Some("mask.png"))),
        (2, with_alpha([100, 200]))
    );
    // 色の画像が代わりの画像でも探す。
    files.image("e_a.png", ColorData::ARGB8, 2, &red(7, 9));
    let (width, pixels) = files.pixels(texture(Some("e.png"), None));
    assert_eq!((width, pixels[0]), (8, [255, 255, 255, 7]));

    assert!(files.load(texture(None, None)).is_none());
}

#[test]
fn 大きさの違うアルファの画像を合わせる() {
    let _lock = common::lock();
    let files = Files::new(init());
    let colors = [[0, 100, 200, 255], [100, 200, 0, 255]];
    files.image("2x1.png", ColorData::XRGB8, 2, &colors);
    files.gray("4x1.png", 4, &[10, 20, 30, 40]);
    files.gray("2x2.png", 2, &[0, 100, 200, 220]);
    // 色を4×1に拡大する。間の画素は、隣との平均になる。
    assert_eq!(
        files.pixels(texture(Some("2x1.png"), Some("4x1.png"))),
        (
            4,
            vec![
                [0, 100, 200, 10],
                [50, 150, 100, 20],
                [100, 200, 0, 30],
                [100, 200, 0, 40]
            ]
        )
    );
    // 幅だけでも色のほうが大きければ、アルファを4×1にする。
    let gray = |v, a| [v, v, v, a];
    assert_eq!(
        files.pixels(texture(Some("4x1.png"), Some("2x2.png"))),
        (
            4,
            vec![gray(10, 0), gray(20, 50), gray(30, 100), gray(40, 100)]
        )
    );
    // 縮小では、飛ばした画素を使わない。
    files.gray("1x1.png", 1, &[9]);
    assert_eq!(
        files.pixels(texture(Some("1x1.png"), Some("2x2.png"))),
        (
            2,
            vec![gray(9, 0), gray(9, 100), gray(9, 200), gray(9, 220)]
        )
    );
    // 縦にも補間する。
    files.gray("2x4.png", 2, &[0; 8]);
    let (width, pixels) = files.pixels(texture(Some("2x4.png"), Some("2x2.png")));
    let alphas: Vec<_> = pixels.iter().map(|pixel| pixel[3]).collect();
    assert_eq!(
        (width, alphas),
        (2, vec![0, 100, 100, 160, 200, 220, 200, 220])
    );
}

#[test]
fn パレットの画像を拡大する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let mut image = BaseImage::new(2, 1, ColorData::PAL8).unwrap();
    image.set_palette(3, get_color(0, 100, 200)).unwrap();
    image.set_palette(8, get_color(100, 0, 50)).unwrap();
    image.set_pixel_pal_code(0, 0, 3).unwrap();
    image.set_pixel_pal_code(1, 0, 8).unwrap();
    files
        .dx
        .save_base_image_to_bmp(files.path("p.bmp"), &image)
        .unwrap();
    files.gray("mask.png", 4, &[1, 2, 3, 4]);
    // パレットの番号ではなく、色を補間する。
    assert_eq!(
        files.pixels(texture(Some("p.bmp"), Some("mask.png"))),
        (
            4,
            vec![
                [0, 100, 200, 1],
                [50, 50, 125, 2],
                [100, 0, 50, 3],
                [100, 0, 50, 4]
            ]
        )
    );
}

#[test]
fn 画像を反転する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let reversed = |color, alpha| Texture {
        reverse: true,
        ..texture(color, alpha)
    };
    let image: Vec<Rgba> = (0..6).map(|i| [i, i * 2, i * 3, 255]).collect();
    files.image("a.png", ColorData::XRGB8, 3, &image);
    let expected: Vec<_> = image.iter().rev().copied().collect();
    assert_eq!(files.pixels(reversed(Some("a.png"), None)), (3, expected));

    // アルファも反転する。大きさを合わせる前に反転する。
    files.gray("b.png", 3, &[10, 20, 30, 40, 50, 60]);
    let (_, pixels) = files.pixels(reversed(Some("a.png"), Some("b.png")));
    assert_eq!(pixels[0], [5, 10, 15, 60]);
    assert_eq!(pixels[5], [0, 0, 0, 10]);
    files.gray("c.png", 6, &[0, 0, 0, 100, 0, 200, 0, 0, 0, 0, 0, 0]);
    let (_, pixels) = files.pixels(reversed(Some("c.png"), None));
    assert_eq!(pixels[6][0], 200);
    files.gray("d.png", 1, &[100]);
    files.gray("e.png", 2, &[10, 30]);
    files.gray("f.png", 4, &[0; 4]);
    let (_, pixels) = files.pixels(reversed(Some("f.png"), Some("e.png")));
    let alphas: Vec<_> = pixels.iter().map(|pixel| pixel[3]).collect();
    assert_eq!(alphas, [30, 20, 10, 10]);

    // 圧縮形式は、展開して反転する。
    // 色の番号は、左上の画素だけ1(青)で、ほかは0(赤)。
    let block = [0x00, 0xF8, 0x1F, 0x00, 1, 0, 0, 0].to_vec();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 4, 4, 1, false, block).unwrap();
    files
        .dx
        .save_texture_image_to_dds(files.path("g.dds"), &image)
        .unwrap();
    let (_, pixels) = files.pixels(reversed(Some("g.dds"), None));
    assert_eq!(pixels[15], [0, 0, 255, 255]);
    assert_eq!(pixels[..15], [[255, 0, 0, 255]; 15]);
}

#[test]
fn 高さの画像を法線マップにする() {
    let _lock = common::lock();
    let files = Files::new(init());
    let bump = |color, length| Texture {
        bump_image_next_pixel_length: Some(length),
        ..texture(Some(color), None)
    };
    files.gray("h.png", 2, &[0, 51, 102, 255]);
    // 右の画素との差a、下の画素との差bから、(-a, -b, 1)の向きを、(n+1)×127.5の切り捨てで表す。
    // (a, b)は、左上から(0.2, 0.4)、(-0.2, 0.8)、(0.6, -0.4)、(-0.6, -0.8)。端の先は、反対側の端。
    let expected = vec![
        [104, 80, 243, 255],
        [147, 48, 225, 255],
        [65, 168, 230, 255],
        [181, 199, 217, 255],
    ];
    assert_eq!(files.pixels(bump("h.png", 1.0)), (2, expected.clone()));
    // 距離が2倍になると、傾きは半分になる。左上は(-0.1, -0.2, 1)の向き。
    let (_, pixels) = files.pixels(bump("h.png", 2.0));
    assert_eq!(pixels[0], [115, 102, 251, 255]);
    // 0以下の距離は、0.000001にする。
    files.gray("i.png", 2, &[0, 255]);
    for length in [0.0, -5.0] {
        assert_eq!(
            files.pixels(bump("i.png", length)),
            (2, vec![[0, 127, 127, 255], [255, 127, 127, 255]])
        );
    }
    // 極端に大きい距離では、平らになる。
    let (_, pixels) = files.pixels(bump("i.png", f32::MAX));
    assert_eq!(pixels, [[127, 127, 255, 255]; 2]);

    // 灰色でない画素があれば、すでに法線マップとみなす。最後の画素だけでもよい。
    for last in [[9, 8, 9, 255], [9, 9, 8, 255]] {
        let image = [[1, 1, 1, 255], [2, 2, 2, 255], [3, 3, 3, 255], last];
        files.image("n.png", ColorData::XRGB8, 2, &image);
        assert_eq!(files.pixels(bump("n.png", 1.0)), (2, image.to_vec()));
    }
    // パレットの画像は、色があっても変換する。
    let mut image = BaseImage::new(1, 1, ColorData::PAL8).unwrap();
    image.set_palette(0, get_color(200, 10, 20)).unwrap();
    files
        .dx
        .save_base_image_to_bmp(files.path("p.bmp"), &image)
        .unwrap();
    assert_eq!(
        files.pixels(bump("p.bmp", 1.0)),
        (1, vec![[127, 127, 255, 255]])
    );
    // 反転は、変換の後に行う。
    let reversed = Texture {
        reverse: true,
        ..bump("h.png", 1.0)
    };
    let expected: Vec<_> = expected.into_iter().rev().collect();
    assert_eq!(files.pixels(reversed), (2, expected));
}

/// 1×1の32ビットのBMP。
fn bmp32(pixels: &[[u8; 4]]) -> Vec<u8> {
    let size = 54 + pixels.len() as u32 * 4;
    let mut data = b"BM".to_vec();
    for value in [size, 0, 54, 40, pixels.len() as u32, 1, 1 | 32 << 16] {
        data.extend(value.to_le_bytes());
    }
    data.extend([0; 24]);
    data.extend(pixels.iter().flatten());
    data
}

#[test]
fn アルファが全て0のbmpを不透明にする() {
    let _lock = common::lock();
    let files = Files::new(init());
    let flagged = |flag| Texture {
        bmp32_all_zero_alpha_to_xrgb8: flag,
        ..texture(Some("a.bmp"), None)
    };
    // ファイルの画素は、青、緑、赤、アルファの順。
    files
        .dir
        .write("a.bmp", bmp32(&[[3, 2, 1, 0], [6, 5, 4, 0]]));
    assert_eq!(
        files.pixels(flagged(true)),
        (2, vec![[1, 2, 3, 255], [4, 5, 6, 255]])
    );
    assert_eq!(
        files.pixels(flagged(false)),
        (2, vec![[1, 2, 3, 0], [4, 5, 6, 0]])
    );
    // 0でないアルファが1つでもあれば、そのまま使う。
    files
        .dir
        .write("a.bmp", bmp32(&[[3, 2, 1, 0], [6, 5, 4, 1]]));
    assert_eq!(
        files.pixels(flagged(true)),
        (2, vec![[1, 2, 3, 0], [4, 5, 6, 1]])
    );
    // BMPでない画像には使わない。
    files.image("a.bmp", ColorData::ARGB8, 1, &[[1, 2, 3, 0]]);
    assert_eq!(files.pixels(flagged(true)), (1, vec![[1, 2, 3, 0]]));
}

#[test]
fn 不正なテクスチャはエラーにする() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    files.dir.write("a.png", b"abc");
    files.gray("b.png", 1, &[1]);
    let unknown = Error::ImageFile(ImageFileError::UnknownFormat);
    for texture in [
        texture(Some("a.png"), None),
        texture(Some("b.png"), Some("a.png")),
    ] {
        assert_eq!(files.try_load(texture).unwrap_err(), unknown);
    }
    files.dir.write("b_a.png", b"abc");
    let result = files.try_load(texture(Some("b.png"), None));
    assert_eq!(result.unwrap_err(), unknown);

    // BC7は、画素の操作が要らなければ使える。
    let format = TextureFormat::Compressed(CompressedFormat::Bc7Unorm);
    let image = TextureImage::new(format, 4, 4, 1, false, vec![0; 16]).unwrap();
    dx.save_texture_image_to_dds(files.path("bc7.dds"), &image)
        .unwrap();
    let bc7 = || texture(Some("bc7.dds"), None);
    let graph = files.load(bc7()).unwrap();
    assert_eq!(dx.graph_texture_format(&graph), Ok(format));
    for texture in [
        texture(Some("bc7.dds"), Some("b.png")),
        Texture {
            reverse: true,
            ..bc7()
        },
        Texture {
            bump_image_next_pixel_length: Some(1.0),
            ..bc7()
        },
    ] {
        assert_eq!(
            files.try_load(texture).map(|_| ()),
            image_error(ImageError::UnsupportedFormat)
        );
    }

    // テクスチャの大きさの上限は、16384。
    let image = base_image(ColorData::XRGB8, 16385, &[WHITE; 16385]);
    dx.save_base_image_to_png(files.path("big.png"), &image, 1)
        .unwrap();
    assert!(matches!(
        files.try_load(texture(Some("big.png"), None)),
        Err(Error::Core(CoreError::Image(
            ImageError::InvalidSize { .. }
        )))
    ));
    drop(graph);
    // 途中で失敗しても、作ったハンドルを残さない。
    assert_eq!(handle_nums(dx), (0, 0));
}

/// メモリにあるファイルを返す。`壊れた`という名前では、読み込みの途中で失敗する。
#[derive(Debug)]
struct Memory(HashMap<PathBuf, Vec<u8>>);

struct BrokenStream;

impl io::Read for BrokenStream {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(ErrorKind::ConnectionReset.into())
    }
}

impl io::Seek for BrokenStream {
    fn seek(&mut self, _: io::SeekFrom) -> io::Result<u64> {
        Ok(10)
    }
}

impl StreamFunction for Memory {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        if path.ends_with("壊れた") {
            return Ok(Box::new(BrokenStream));
        }
        match self.0.get(path) {
            Some(data) => Ok(Box::new(io::Cursor::new(data.clone()))),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn 独自の読み込み方法でテクスチャを読み込む() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    files.gray("a.png", 1, &[77]);
    let image = fs::read(files.path("a.png")).unwrap();
    let model = |name: &str| mv1(source("f", vec![texture(Some(name), None)]));
    dx.change_stream_function(Some(Arc::new(Memory(HashMap::from([
        ("data/a.mv1".into(), model("a.png")),
        ("data/b.mv1".into(), model("壊れた")),
        ("data/a.png".into(), image),
    ])))));
    // カレントディレクトリがない読み込み方法では、相対パスのまま、モデルのフォルダーから探す。
    let model = dx.load_model("data/a.mv1").unwrap();
    let graph = model_textures(dx, &model).unwrap().remove(0).unwrap();
    assert_eq!(pixels(dx, &graph, 0), (1, vec![[77, 77, 77, 255]]));
    // 開いた後の失敗は、エラーにする。
    assert!(matches!(
        dx.load_model("data/b.mv1"),
        Err(Error::Core(CoreError::File(FileError::Io { .. })))
    ));
}

#[test]
fn メモリから読み込む() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    files.gray("a.png", 1, &[10]);
    files.gray("b.png", 1, &[20]);
    let read = |name| fs::read(files.path(name)).unwrap();
    let images = HashMap::from([
        (Path::new("tex/a.bin"), read("a.png")),
        (Path::new("tex/b"), read("b.png")),
    ]);
    let file_image = mv1(source(
        "f",
        vec![
            texture(Some("tex/a.bmp"), None),
            texture(Some("tex/a.bin"), Some("tex/b")),
            texture(Some("tex/c"), Some("tex/d")),
        ],
    ));
    let names = RefCell::new(Vec::new());
    let read_file = |name: &Path| {
        names.borrow_mut().push(name.to_str().unwrap().to_owned());
        // 読み込みの途中でも、ほかの関数を使える。
        assert_eq!(dx.handle_num(HandleType::Model), 0);
        images.get(name).cloned()
    };
    let model = dx
        .load_model_from_mem(&file_image, read_file, &defaults())
        .unwrap();
    assert_eq!(model_data(dx, &model).unwrap().name(), "");
    // モデルに記録された名前を、そのまま渡す。
    assert_eq!(
        names.take(),
        [
            "tex/a.bmp",
            "tex/a.bin",
            "tex/a_a.bmp",
            "tex/a.bin",
            "tex/b",
            "tex/c",
            "tex/d"
        ]
    );
    let colors: Vec<_> = model_textures(dx, &model)
        .unwrap()
        .iter()
        .map(|graph| pixels(dx, graph.as_ref().unwrap(), 0).1[0])
        .collect();
    assert_eq!(colors, [[10, 10, 10, 255], [10, 10, 10, 20], WHITE]);
    assert_eq!(handle_nums(dx), (1, 3));

    // 読み込まない設定では、関数を呼ばず、画像を作らない。
    let options = LoadModelOptions {
        texture_load: false,
        ..defaults()
    };
    let model = dx
        .load_model_from_mem(&file_image, |_| panic!("呼ばない"), &options)
        .unwrap();
    assert!(matches!(
        model_textures(dx, &model).unwrap()[..],
        [None, None, None]
    ));
    assert_eq!(model_data(dx, &model).unwrap().textures().len(), 3);
}

fn param() -> MaterialParam {
    let color = |v: f32| ColorF::new(v, v + 0.25, v + 0.5, v + 0.75);
    MaterialParam {
        diffuse: color(0.0),
        ambient: color(1.0),
        specular: color(2.0),
        emissive: color(3.0),
        power: 12.5,
    }
}

/// xy平面の四角形の頂点。法線は、長さが1で、頂点ごとに違う。
fn vertices() -> [ModelVertex; 4] {
    [
        (0.0, 0.0, Vector::new(0.0, 0.0, -1.0)),
        (0.0, 1.0, Vector::new(1.0, 0.0, 0.0)),
        (1.0, 1.0, Vector::new(0.0, 1.0, 0.0)),
        (1.0, 0.0, Vector::new(0.6, 0.8, 0.0)),
    ]
    .map(|(x, y, normal)| ModelVertex {
        position: Vector::new(x, y, 2.0),
        normal,
        diffuse: ColorU8::new(51, 7 + x as u8, 102, 254 + y as u8),
        uv: (x * 2.0, 1.0 - y),
    })
}

#[test]
fn 頂点からモデルを作る() {
    let _lock = common::lock();
    let dx = init();
    let vertices = vertices();
    let indices = [0, 1, 2, 0, 2, 3];
    let model = dx
        .create_simple_model(&vertices, &indices, &param(), None, &defaults())
        .unwrap();
    let data = model_data(&dx, &model).unwrap();
    assert_eq!((data.name(), data.right_hand()), ("", false));
    let [frame] = data.frames() else { panic!() };
    assert_eq!((frame.name.as_str(), frame.parent), ("Frame", None));
    assert_eq!(frame.scale, Vector::new(1.0, 1.0, 1.0));
    assert!(frame.visible);
    let expected = Material {
        name: "Material".to_owned(),
        diffuse: param().diffuse,
        ambient: param().ambient,
        specular: param().specular,
        emissive: param().emissive,
        power: 12.5,
        ..Default::default()
    };
    assert_eq!(data.materials(), std::slice::from_ref(&expected));
    assert!(data.textures().is_empty() && data.anim_sets().is_empty());

    let [mesh] = data.meshes() else { panic!() };
    // 頂点カラーは持つが、既定では材質の色を使う。
    assert_eq!(
        (mesh.back_culling, mesh.use_vertex_diffuse_color),
        (MeshCulling::Left, false)
    );
    let corners: Vec<_> = mesh
        .faces
        .iter()
        .flat_map(|face| face.vertices)
        .map(|index| {
            let vertex = mesh.vertices[index as usize];
            (
                frame.positions[vertex.position as usize].position,
                frame.normals[vertex.normal as usize].normal,
                vertex.diffuse,
                mesh.vertex_uvs(index as usize).to_vec(),
            )
        })
        .collect();
    let expected_corners = indices.map(|index| {
        let vertex = vertices[index as usize];
        let (x, y) = (vertex.position.x, vertex.position.y);
        (
            vertex.position,
            vertex.normal,
            vertex.diffuse,
            vec![[x * 2.0, 1.0 - y]],
        )
    });
    assert_eq!(corners, expected_corners);

    // 画像を渡すと、ディフューズマップになる。画像は共有する。
    let graph = dx.make_graph(2, 2).unwrap();
    let model = dx
        .create_simple_model(&vertices, &indices, &param(), Some(&graph), &defaults())
        .unwrap();
    assert_eq!(handle_nums(&dx), (2, 1));
    let data = model_data(&dx, &model).unwrap();
    let expected_texture = Texture {
        name: "Texture".to_owned(),
        filter_mode: FilterMode::Anisotropic,
        ..texture(None, None)
    };
    assert_eq!(data.textures(), [expected_texture]);
    let expected = Material {
        diffuse_layers: vec![MaterialLayer {
            texture: Some(0),
            blend_type: LayerBlendType::Translucent,
        }],
        ..expected
    };
    assert_eq!(data.materials(), [expected]);
    drop(graph);
    assert_eq!(handle_nums(&dx), (2, 1));
    assert!(model_textures(&dx, &model).unwrap()[0].is_some());
    drop(model);
    assert_eq!(handle_nums(&dx), (1, 0));
}

#[test]
fn 頂点からのモデルにも設定を適用する() {
    let _lock = common::lock();
    let dx = init();
    let options = LoadModelOptions {
        re_make_normal: true,
        ..defaults()
    };
    let model = dx
        .create_simple_model(&vertices(), &[0, 1, 2], &param(), None, &options)
        .unwrap();
    // 時計回りに見える側が表なので、計算し直した法線は手前を向く。
    let data = model_data(&dx, &model).unwrap();
    let mesh = &data.meshes()[0];
    for vertex in &mesh.vertices {
        assert_eq!(
            data.frames()[0].normals[vertex.normal as usize].normal,
            Vector::new(0.0, 0.0, -1.0)
        );
    }
}

#[test]
fn 不正な頂点の番号はエラーにする() {
    let _lock = common::lock();
    let dx = init();
    let create =
        |indices: &[u32]| dx.create_simple_model(&vertices(), indices, &param(), None, &defaults());
    for indices in [&[0][..], &[0, 1], &[0, 1, 2, 3]] {
        assert!(matches!(
            create(indices),
            Err(Error::Core(CoreError::InvalidArgument {
                name: "indices",
                ..
            }))
        ));
    }
    for index in [4, u32::MAX] {
        assert!(matches!(
            create(&[0, 1, index]),
            Err(Error::Model(ModelError::InvalidSource { .. }))
        ));
    }
    // 三角形がなければ、メッシュのないモデルになる。
    let model = create(&[]).unwrap();
    let data = model_data(&dx, &model).unwrap();
    assert_eq!((data.frames().len(), data.meshes().len()), (1, 0));
}

#[test]
fn モデルを複製する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    files.gray("a.png", 4, &[0, 100, 200, 50]);
    let textures = vec![texture(Some("a.png"), None), texture(None, None)];
    let path = files.dir.write("m.mv1", mv1(source("f", textures)));
    let model = dx.load_model(path).unwrap();
    let data = model_data(dx, &model).unwrap();
    assert_eq!(handle_nums(dx), (1, 1));

    // `clone`は、同じハンドルを表す。
    let same = model.clone();
    assert_eq!(handle_nums(dx), (1, 1));
    // 複製は、別のハンドルになり、画像を共有する。
    let duplicate = dx.duplicate_model(&same).unwrap();
    assert_eq!(handle_nums(dx), (2, 1));
    // 完全な複製は、画像も別になる。
    let clone = dx.create_clone_model(&duplicate).unwrap();
    assert_eq!(handle_nums(dx), (3, 2));

    let graph = |model: &Model| model_textures(dx, model).unwrap().remove(0).unwrap();
    // 元の画像を書き換えても、完全な複製は変わらない。
    let (width, mut expected) = pixels(dx, &graph(&model), 0);
    let mip_map = pixels(dx, &graph(&model), 2);
    assert_eq!(dx.graph_mipmap_count(&graph(&clone)), Ok(3));
    let rect = Rect::new(0, 0, 1, 1);
    dx.fill_rect_graph(&graph(&model), rect, get_color(9, 9, 9))
        .unwrap();
    assert_eq!(pixels(dx, &graph(&clone), 0), (width, expected.clone()));
    assert_eq!(pixels(dx, &graph(&clone), 2), mip_map);
    expected[0] = [9, 9, 9, 255];
    assert_eq!(pixels(dx, &graph(&duplicate), 0), (width, expected.clone()));

    // 元のモデルを破棄しても使える。
    drop((model, same));
    assert_eq!(handle_nums(dx), (2, 2));
    for model in [&duplicate, &clone] {
        assert_eq!(model_data(dx, model).unwrap(), data);
        assert!(model_textures(dx, model).unwrap()[1].is_none());
    }
    assert_eq!(pixels(dx, &graph(&duplicate), 0), (width, expected));
    drop(duplicate);
    assert_eq!(handle_nums(dx), (1, 1));
    drop(clone);
    assert_eq!(handle_nums(dx), (0, 0));

    // 利用者が渡した画像は、完全な複製でも共有する。
    let graph = dx.make_graph(1, 1).unwrap();
    let model = dx
        .create_simple_model(&vertices(), &[0, 1, 2], &param(), Some(&graph), &defaults())
        .unwrap();
    let _clone = dx.create_clone_model(&model).unwrap();
    assert_eq!(handle_nums(dx), (2, 1));
}

#[test]
fn 圧縮形式の画像を複製する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let data: Vec<u8> = (0..32).collect();
    let image = TextureImage::new(format, 8, 8, 1, false, data.clone()).unwrap();
    dx.save_texture_image_to_dds(files.path("a.dds"), &image)
        .unwrap();
    let (model, _) = files.try_load(texture(Some("a.dds"), None)).unwrap();
    let clone = dx.create_clone_model(&model).unwrap();
    let graph = model_textures(dx, &clone).unwrap().remove(0).unwrap();
    assert_eq!(dx.graph_texture_format(&graph), Ok(format));
    assert_eq!(read_back_compressed_graph(dx, &graph, 0, 0).unwrap(), data);
}

#[test]
fn 浮動小数点数の画像を使う() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let mut image = BaseImage::new(2, 1, ColorData::ARGBF32).unwrap();
    let color = ColorF::new(2.0, -1.0, 0.5, 0.25);
    image.set_pixel_f(0, 0, color).unwrap();
    dx.save_base_image_to_dds(files.path("a.dds"), &image)
        .unwrap();
    // 成分の範囲を保つ。灰色でないので、法線マップとみなす。
    let graph = files
        .load(Texture {
            bump_image_next_pixel_length: Some(1.0),
            ..texture(Some("a.dds"), None)
        })
        .unwrap();
    let image = read_back_graph_surface(dx, &graph, 0, 0).unwrap();
    assert_eq!(image.get_pixel_f(0, 0), Ok(color));
    assert_eq!(rgba(image.get_pixel(1, 0).unwrap()), [0; 4]);
}

#[test]
fn モデルを保存する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let mut animated = source("腕", vec![texture(Some("ない.png"), None)]);
    animated.anim_sets = vec![anim_set()];
    let path = files.dir.write("人.mv1", mv1(animated));
    let model = dx.load_model(path).unwrap();
    let data = model_data(dx, &model).unwrap();

    let path = files.dir.write("保存.mv1", "上書きする内容");
    let saved =
        || -> ModelData { load_mv1(&fs::read(&path).unwrap(), "人", &defaults()).unwrap() };
    dx.save_model_to_mv1_file(&model, &path, None, &lossless())
        .unwrap();
    assert_eq!(saved(), data);
    let options = SaveMv1Options {
        save_type: SaveMv1Type::Mesh,
        ..lossless()
    };
    dx.save_model_to_mv1_file(&model, &path, None, &options)
        .unwrap();
    assert!(saved().anim_sets().is_empty());

    // ほかのモデルのアニメーションを付ける。
    let load = |frame| {
        dx.load_model_from_mem(&mv1(source(frame, vec![])), |_| None, &defaults())
            .unwrap()
    };
    dx.save_model_to_mv1_file(&load("腕"), &path, Some(&model), &lossless())
        .unwrap();
    assert_eq!(saved().anim_sets(), data.anim_sets());
    assert!(saved().textures().is_empty());

    // 対応するフレームがなければ、ファイルを変えない。
    let before = fs::read(&path).unwrap();
    assert_eq!(
        dx.save_model_to_mv1_file(&load("脚"), &path, Some(&model), &lossless()),
        Err(Error::Model(ModelError::AnimTargetNotFound {
            name: "腕".to_owned()
        }))
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    let path = files.path("ない/a.mv1");
    let Err(Error::Model(ModelError::Save {
        path: error_path,
        source,
    })) = dx.save_model_to_mv1_file(&model, &path, None, &lossless())
    else {
        panic!()
    };
    assert_eq!((error_path, source.kind()), (path, ErrorKind::NotFound));
}

#[test]
fn 頂点から作ったモデルを保存する() {
    let _lock = common::lock();
    let files = Files::new(init());
    let dx = &files.dx;
    let graph = dx.make_graph(1, 1).unwrap();
    let model = dx
        .create_simple_model(&vertices(), &[0, 1, 2], &param(), Some(&graph), &defaults())
        .unwrap();
    let path = files.path("a.mv1");
    dx.save_model_to_mv1_file(&model, &path, None, &lossless())
        .unwrap();
    // 渡した画像は保存しないので、読み込んだモデルのテクスチャには画像がない。
    let loaded = dx.load_model(&path).unwrap();
    let data = model_data(dx, &loaded).unwrap();
    let original = model_data(dx, &model).unwrap();
    assert_eq!(data.textures(), original.textures());
    assert_eq!(data.meshes(), original.meshes());
    assert!(model_textures(dx, &loaded).unwrap()[0].is_none());
}

#[test]
fn 別のdxのモデルは使えない() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let old = init();
    let create = |dx: &Dx, graph: Option<&Graph>| {
        dx.create_simple_model(&vertices(), &[0, 1, 2], &param(), graph, &defaults())
    };
    let old_model = create(&old, None).unwrap();
    let old_graph = old.make_graph(1, 1).unwrap();
    drop(old);
    let dx = init();
    let model = create(&dx, None).unwrap();
    let mismatch = Err(Error::HandleOwnerMismatch);
    assert_eq!(create(&dx, Some(&old_graph)).map(|_| ()), mismatch);
    assert_eq!(dx.duplicate_model(&old_model).map(|_| ()), mismatch);
    assert_eq!(dx.create_clone_model(&old_model).map(|_| ()), mismatch);
    let path = dir.0.join("a.mv1");
    for (model, anim_model) in [(&old_model, None), (&model, Some(&old_model))] {
        assert_eq!(
            dx.save_model_to_mv1_file(model, &path, anim_model, &lossless()),
            mismatch
        );
    }
    assert!(!path.exists());
    assert_eq!(handle_nums(&dx), (1, 0));
}

#[test]
fn モデルの情報を出力する() {
    let _lock = common::lock();
    let log = TempDir::new();
    let dx = common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&log.0)
        .init()
        .unwrap();
    let options = LoadModelOptions {
        use_pack_draw: true,
        ..defaults()
    };
    let path = log.0.join("人.mv1");
    fs::write(&path, mv1(source("f", vec![]))).unwrap();
    let model = dx.load_model_with_options(&path, &options).unwrap();
    let duplicate = dx.duplicate_model(&model).unwrap();
    dx.dump_handle_info(HandleType::Model).unwrap();
    let text = fs::read(log.0.join("Log.txt")).unwrap();
    let text = String::from_utf8_lossy(&text);
    let info = "名前 人、フレーム 1、メッシュ 1、共有 2、複数同時の描画";
    assert_eq!(text.matches(info).count(), 2, "{text}");
    assert_eq!(format!("{model:?}"), "Model { .. }");
    drop(duplicate);

    // 完全な複製と、頂点から作るモデルにも、設定を引き継ぐ。
    let clone = dx.create_clone_model(&model).unwrap();
    drop(model);
    let simple = dx
        .create_simple_model(&vertices(), &[0, 1, 2], &param(), None, &options)
        .unwrap();
    dx.dump_handle_info(HandleType::Model).unwrap();
    let text = fs::read(log.0.join("Log.txt")).unwrap();
    let text = String::from_utf8_lossy(&text);
    assert_eq!(text.matches("共有 1、複数同時の描画").count(), 2, "{text}");
    drop([clone, simple]);
}
