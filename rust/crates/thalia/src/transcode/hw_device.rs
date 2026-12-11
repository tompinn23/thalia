//! A GPU that frames can live on between decoding and encoding (Thalia.Transcode.HwDevice). The
//! ffmpeg device is always named `gpu`, so filters and `-filter_hw_device` refer to it the same
//! way for each.

/// A GPU frames can live on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HwDevice {
    Cuda,
    Qsv,
    Vaapi,
}

/// What kind of encoder: software, or a GPU's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Software,
    Nvenc,
    Qsv,
    Amf,
    Vaapi,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Software => "software",
            Kind::Nvenc => "nvenc",
            Kind::Qsv => "qsv",
            Kind::Amf => "amf",
            Kind::Vaapi => "vaapi",
        }
    }
}

impl HwDevice {
    pub fn as_str(self) -> &'static str {
        match self {
            HwDevice::Cuda => "cuda",
            HwDevice::Qsv => "qsv",
            HwDevice::Vaapi => "vaapi",
        }
    }

    /// The device a hardware encoder takes frames from; None when its frames come from system
    /// memory. AMF takes D3D11 frames, which no filter here produces: it encodes from system
    /// memory.
    pub fn for_encoder(kind: Kind) -> Option<HwDevice> {
        match kind {
            Kind::Nvenc => Some(HwDevice::Cuda),
            Kind::Qsv => Some(HwDevice::Qsv),
            Kind::Vaapi => Some(HwDevice::Vaapi),
            Kind::Amf | Kind::Software => None,
        }
    }

    /// The device frames must be uploaded to for this encoder, when they're in system memory;
    /// None for encoders that take them from there (software, AMF) or from CUDA frames as they
    /// come.
    pub fn upload_target(kind: Kind) -> Option<HwDevice> {
        match kind {
            Kind::Vaapi => Some(HwDevice::Vaapi),
            Kind::Qsv => Some(HwDevice::Qsv),
            _ => None,
        }
    }

    /// Creates the device: global options, before any `-i`. Quick Sync sits on D3D11 on Windows
    /// and on VAAPI on Linux; `vaapi_device` is the DRM render node.
    pub fn init_args(self, windows: bool, vaapi_device: &str) -> Vec<String> {
        let v: Vec<String> = match (self, windows) {
            (HwDevice::Cuda, _) => vec!["-init_hw_device".into(), "cuda=gpu".into()],
            (HwDevice::Qsv, true) => vec![
                "-init_hw_device".into(),
                "d3d11va=dx".into(),
                "-init_hw_device".into(),
                "qsv=gpu@dx".into(),
            ],
            (HwDevice::Qsv, false) => vec![
                "-init_hw_device".into(),
                format!("vaapi=va:{vaapi_device}"),
                "-init_hw_device".into(),
                "qsv=gpu@va".into(),
            ],
            (HwDevice::Vaapi, _) => {
                vec![
                    "-init_hw_device".into(),
                    format!("vaapi=gpu:{vaapi_device}"),
                ]
            }
        };
        v
    }

    /// Decodes stream `stream` on the device, keeping the frames there: input options, before
    /// its `-i`. CUDA and VAAPI are hwaccels of FFmpeg's own decoders; Quick Sync isn't, and has
    /// a decoder per codec instead (`hevc_qsv`), picked for this stream only.
    pub fn decode_args(self, codec: &str, stream: i64) -> Vec<String> {
        let name = self.as_str();
        let mut args: Vec<String> = vec![
            "-hwaccel".into(),
            name.into(),
            "-hwaccel_device".into(),
            "gpu".into(),
            "-hwaccel_output_format".into(),
            name.into(),
        ];
        if self == HwDevice::Qsv {
            args.push(format!("-c:{stream}"));
            args.push(qsv_decoder(codec));
        }
        args
    }

    /// The system-memory format frames of this bit depth come back from a GPU in.
    pub fn download_format(bit_depth: i64) -> &'static str {
        if bit_depth > 8 { "p010le" } else { "nv12" }
    }
}

fn qsv_decoder(codec: &str) -> String {
    if codec == "mpeg2video" {
        "mpeg2_qsv".into()
    } else {
        format!("{codec}_qsv")
    }
}
