//! OHOS 空后端 cpal 替身（仅 `soundcraft-playback` 用到的 API 面）。
//!
//! 真 `cpal` 对 `target_os = "linux"`（OHOS 亦如此）走 ALSA 后端，依赖 `libasound`，
//! 而鸿蒙 NDK sysroot 没有 `libasound`，编译必然失败。本 shim 用 `[patch.crates-io]`
//! 在本 OHOS 构建里替换 `cpal`：提供一个「无设备」后端——`default_host()` 无输出/输入设备，
//! `build_*_stream` 返回错误。于是 `soundcraft_playback::Player::open` 找不到设备，
//! 优雅退化为静音时钟（`silent_clock`），编辑/离线合成/导出全部可用，仅无实时播放/录音。
//!
//! 只暴露 `soundcraft-playback` 实际调用到的类型与方法，签名对齐 `cpal` 0.18。
#![allow(dead_code, clippy::all)]

/// 帧计数（`cpal::FrameCount`）。
pub type FrameCount = u32;

/// 采样格式。对齐 `cpal::SampleFormat`（`#[non_exhaustive]`，与真 cpal 一致，
/// 故 `soundcraft-playback` 的 match 都带通配臂）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleFormat {
    F32,
    F64,
    I8,
    I16,
    I24,
    I32,
    I64,
    U8,
    U16,
    U24,
    U32,
    U64,
}

impl std::fmt::Display for SampleFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            SampleFormat::F32 => "f32",
            SampleFormat::F64 => "f64",
            SampleFormat::I8 => "i8",
            SampleFormat::I16 => "i16",
            SampleFormat::I24 => "i24",
            SampleFormat::I32 => "i32",
            SampleFormat::I64 => "i64",
            SampleFormat::U8 => "u8",
            SampleFormat::U16 => "u16",
            SampleFormat::U24 => "u24",
            SampleFormat::U32 => "u32",
            SampleFormat::U64 => "u64",
        };
        f.write_str(s)
    }
}

impl SampleFormat {
    pub fn bytes_per_frame(&self) -> usize {
        match self {
            SampleFormat::F32 => 4,
            SampleFormat::F64 => 8,
            SampleFormat::I8 | SampleFormat::U8 => 1,
            SampleFormat::I16 | SampleFormat::U16 => 2,
            SampleFormat::I24 | SampleFormat::U24 => 3,
            SampleFormat::I32 | SampleFormat::U32 => 4,
            SampleFormat::I64 | SampleFormat::U64 => 8,
        }
    }
    pub fn is_float(&self) -> bool {
        matches!(self, SampleFormat::F32 | SampleFormat::F64)
    }
    pub fn sample_bits(&self) -> u32 {
        (self.bytes_per_frame() * 8) as u32
    }
}

/// 请求的缓冲大小。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferSize {
    Default,
    Fixed(FrameCount),
}

/// 设备可接受的缓冲范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportedBufferSize {
    Range { min: FrameCount, max: FrameCount },
    Unknown,
}

/// 一个具体的流配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_size: BufferSize,
    pub sample_format: SampleFormat,
}

impl StreamConfig {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn buffer_size(&self) -> BufferSize {
        self.buffer_size
    }
    pub fn sample_format(&self) -> SampleFormat {
        self.sample_format
    }
}

/// 设备在给定格式下支持的一个具体配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupportedStreamConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_size: SupportedBufferSize,
    pub sample_format: SampleFormat,
}

impl SupportedStreamConfig {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn buffer_size(&self) -> &SupportedBufferSize {
        &self.buffer_size
    }
    pub fn sample_format(&self) -> SampleFormat {
        self.sample_format
    }
    /// 转成请求用配置（本 shim 无设备，`buffer_size` 取 `Default`）。
    pub fn config(&self) -> StreamConfig {
        StreamConfig {
            sample_rate: self.sample_rate,
            channels: self.channels,
            buffer_size: BufferSize::Default,
            sample_format: self.sample_format,
        }
    }
}

/// 设备在给定格式下支持的一组速率范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupportedStreamConfigRange {
    min_sample_rate: u32,
    max_sample_rate: u32,
    channels: u16,
    buffer_size: SupportedBufferSize,
    sample_format: SampleFormat,
}

impl SupportedStreamConfigRange {
    pub fn new(
        channels: u16,
        min_sample_rate: u32,
        max_sample_rate: u32,
        supported_buffer_size: SupportedBufferSize,
        sample_format: SampleFormat,
    ) -> Self {
        Self {
            min_sample_rate,
            max_sample_rate,
            channels,
            buffer_size: supported_buffer_size,
            sample_format,
        }
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn buffer_size(&self) -> &SupportedBufferSize {
        &self.buffer_size
    }
    pub fn sample_format(&self) -> SampleFormat {
        self.sample_format
    }
    pub fn min_sample_rate(&self) -> u32 {
        self.min_sample_rate
    }
    pub fn max_sample_rate(&self) -> u32 {
        self.max_sample_rate
    }
    pub fn contains_rate(&self, rate: u32) -> bool {
        (self.min_sample_rate..=self.max_sample_rate).contains(&rate)
    }
    /// 取该格式下在 `sample_rate` 处的具体配置；本 shim 无设备，永远返回 `None`。
    pub fn try_with_sample_rate(&self, _sample_rate: u32) -> Option<SupportedStreamConfig> {
        None
    }
}

/// 音频错误种类（`non_exhaustive`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    DeviceNotAvailable,
    StreamInvalidated,
    DeviceBusy,
    DeviceChanged,
    HostUnavailable,
    Xrun,
    BackendError,
}

/// 音频操作错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    message: String,
}

impl Error {
    pub fn new(kind: ErrorKind) -> Self {
        Self { kind, message: String::new() }
    }
    pub fn with_message(kind: ErrorKind, msg: impl Into<String>) -> Self {
        Self { kind, message: msg.into() }
    }
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
    pub fn description(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}
impl std::error::Error for Error {}

/// 主机标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostId(usize);

impl HostId {
    pub fn name(&self) -> &str {
        // 唯一空主机。
        "OHOS"
    }
}

/// 设备描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceDescription {
    name: &'static str,
}

impl DeviceDescription {
    pub fn name(&self) -> &str {
        self.name
    }
}

/// 输出流回调信息。
#[derive(Debug, Clone, Copy, Default)]
pub struct OutputCallbackInfo {
    channel_count: u16,
    sample_rate: u32,
}

impl OutputCallbackInfo {
    pub fn channel_count(&self) -> u16 {
        self.channel_count
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn latency(&self) -> Option<Duration> {
        None
    }
    pub fn instant(&self) -> StreamInstant {
        StreamInstant(0)
    }
}

/// 输入流回调信息。
#[derive(Debug, Clone, Copy, Default)]
pub struct InputCallbackInfo {
    channel_count: u16,
    sample_rate: u32,
}

impl InputCallbackInfo {
    pub fn channel_count(&self) -> u16 {
        self.channel_count
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn latency(&self) -> Option<Duration> {
        None
    }
    pub fn instant(&self) -> StreamInstant {
        StreamInstant(0)
    }
}

/// 单调时钟刻度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StreamInstant(u64);

impl StreamInstant {
    pub fn from_nanos(n: u64) -> Self {
        Self(n)
    }
    pub fn as_nanos(&self) -> u64 {
        self.0
    }
}

use std::time::Duration;

/// 音频主机。空后端：无默认设备、无设备列表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    id: HostId,
}

/// 音频设备。空后端占位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    desc: &'static str,
}

/// 音频流。空后端占位。
#[derive(Debug, Clone)]
pub struct Stream {
    _private: (),
}

/// 输出流构建选项。
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamOptions;

// ===================== 自由函数（空后端） =====================

fn host_id() -> HostId {
    HostId(0)
}

pub fn available_hosts() -> Vec<HostId> {
    vec![host_id()]
}

pub fn default_host() -> Host {
    Host { id: host_id() }
}

pub fn host_from_id(id: HostId) -> Result<Host, Error> {
    if id == host_id() {
        Ok(Host { id })
    } else {
        Err(Error::new(ErrorKind::HostUnavailable))
    }
}

// ===================== traits =====================

pub trait HostTrait {
    fn id(&self) -> HostId;
    fn default_output_device(&self) -> Option<Device>;
    fn default_input_device(&self) -> Option<Device>;
    fn output_devices(&self) -> Result<std::vec::IntoIter<Device>, Error>;
    fn input_devices(&self) -> Result<std::vec::IntoIter<Device>, Error>;
}

impl HostTrait for Host {
    fn id(&self) -> HostId {
        self.id
    }
    fn default_output_device(&self) -> Option<Device> {
        None
    }
    fn default_input_device(&self) -> Option<Device> {
        None
    }
    fn output_devices(&self) -> Result<std::vec::IntoIter<Device>, Error> {
        Ok(Vec::new().into_iter())
    }
    fn input_devices(&self) -> Result<std::vec::IntoIter<Device>, Error> {
        Ok(Vec::new().into_iter())
    }
}

pub trait DeviceTrait {
    fn description(&self) -> Result<DeviceDescription, Error>;
    fn default_output_config(&self) -> Result<SupportedStreamConfig, Error>;
    fn default_input_config(&self) -> Result<SupportedStreamConfig, Error>;
    fn supported_output_configs(&self) -> Result<std::vec::IntoIter<SupportedStreamConfigRange>, Error>;
    fn supported_input_configs(&self) -> Result<std::vec::IntoIter<SupportedStreamConfigRange>, Error>;
    fn build_output_stream<T, F, G>(
        &self,
        _config: StreamConfig,
        _data_callback: F,
        _error_callback: G,
        _stream_options: Option<StreamOptions>,
    ) -> Result<Stream, Error>
    where
        T: Sample,
        F: FnMut(&mut [T], &OutputCallbackInfo),
        G: FnMut(Error);
    fn build_input_stream<T, F, G>(
        &self,
        _config: StreamConfig,
        _data_callback: F,
        _error_callback: G,
        _stream_options: Option<StreamOptions>,
    ) -> Result<Stream, Error>
    where
        T: Sample,
        F: FnMut(&[T], &InputCallbackInfo),
        G: FnMut(Error);
}

impl DeviceTrait for Device {
    fn description(&self) -> Result<DeviceDescription, Error> {
        Ok(DeviceDescription { name: self.desc })
    }
    fn default_output_config(&self) -> Result<SupportedStreamConfig, Error> {
        Err(Error::new(ErrorKind::DeviceNotAvailable))
    }
    fn default_input_config(&self) -> Result<SupportedStreamConfig, Error> {
        Err(Error::new(ErrorKind::DeviceNotAvailable))
    }
    fn supported_output_configs(&self) -> Result<std::vec::IntoIter<SupportedStreamConfigRange>, Error> {
        Ok(Vec::new().into_iter())
    }
    fn supported_input_configs(&self) -> Result<std::vec::IntoIter<SupportedStreamConfigRange>, Error> {
        Ok(Vec::new().into_iter())
    }
    fn build_output_stream<T, F, G>(
        &self,
        _config: StreamConfig,
        _data_callback: F,
        _error_callback: G,
        _stream_options: Option<StreamOptions>,
    ) -> Result<Stream, Error>
    where
        T: Sample,
        F: FnMut(&mut [T], &OutputCallbackInfo),
        G: FnMut(Error),
    {
        Err(Error::new(ErrorKind::DeviceNotAvailable))
    }
    fn build_input_stream<T, F, G>(
        &self,
        _config: StreamConfig,
        _data_callback: F,
        _error_callback: G,
        _stream_options: Option<StreamOptions>,
    ) -> Result<Stream, Error>
    where
        T: Sample,
        F: FnMut(&[T], &InputCallbackInfo),
        G: FnMut(Error),
    {
        Err(Error::new(ErrorKind::DeviceNotAvailable))
    }
}

pub trait StreamTrait {
    fn play(&self) -> Result<(), Error>;
    fn pause(&self) -> Result<(), Error>;
    fn clear_buffers(&self) -> Result<(), Error>;
    fn now(&self) -> StreamInstant;
    /// 当前运行缓冲大小（`cpal` 0.18 在 `StreamTrait` 上）。空后端无设备，报 0，
    /// `stream.rs` 的 `running_buffer` 以 `filter(|n| *n > 0)` 滤掉 0 → None，等价"后端无法报告"。
    fn buffer_size(&self) -> Result<FrameCount, Error>;
}

impl StreamTrait for Stream {
    fn play(&self) -> Result<(), Error> {
        Ok(())
    }
    fn pause(&self) -> Result<(), Error> {
        Ok(())
    }
    fn clear_buffers(&self) -> Result<(), Error> {
        Ok(())
    }
    fn now(&self) -> StreamInstant {
        StreamInstant(0)
    }
    fn buffer_size(&self) -> Result<FrameCount, Error> {
        Ok(0)
    }
}

/// `cpal::traits` 子模块：`soundcraft-playback` 通过 `cpal::traits::{HostTrait, DeviceTrait,
/// StreamTrait}` 引用这三个 trait，故在此 re-export（trait 本体定义在 crate 根，实现也在根）。
pub mod traits {
    pub use super::{DeviceTrait, HostTrait, StreamTrait};
}

// ===================== 采样类型（对齐 dasp_sample，经 `cpal` re-export） =====================
//
// 真 cpal 的 `Sample`/`FromSample` 来自 `dasp_sample`：`Sample` 提供
// `from_sample<S>(s) -> Self where Self: FromSample<S>`，委托 `FromSample::from_sample_`。
// `soundcraft-playback` 只用到 `Sample::from_sample`、`SizedSample`、`FromSample` 三样，
// 这里复刻该最小面即可，无需 dasp_sample 的 `Signed/Float/EQUILIBRIUM/Duplex` 全貌。

/// `cpal::Sample`（dasp_sample）：定长采样类型的公共面。
pub trait Sample: Copy + Clone + PartialOrd + PartialEq {
    /// 从实现 `FromSample<Self>` 的 `S` 转成 `Self`（对齐 dasp_sample 的 `Sample::from_sample`）。
    fn from_sample<S>(s: S) -> Self
    where
        S: Sample,
        Self: FromSample<S>,
    {
        <Self as FromSample<S>>::from_sample_impl(s)
    }
}

/// `cpal::FromSample`（dasp_sample）：`Self: FromSample<T>` 表示能从 `T` 构造 `Self`。
pub trait FromSample<T: Sample>: Sized {
    fn from_sample_impl(s: T) -> Self;
}

/// `cpal::SizedSample`：定长采样；`FORMAT` 为其对应 `SampleFormat`（对齐真 cpal 0.18）。
pub trait SizedSample: Sample {
    const FORMAT: SampleFormat;
}

macro_rules! impl_sample {
    ($t:ty, $fmt:expr) => {
        impl Sample for $t {}
        impl SizedSample for $t {
            const FORMAT: SampleFormat = $fmt;
        }
        impl FromSample<$t> for $t {
            fn from_sample_impl(s: $t) -> Self {
                s
            }
        }
    };
}
impl_sample!(f32, SampleFormat::F32);
impl_sample!(f64, SampleFormat::F64);
impl_sample!(i8, SampleFormat::I8);
impl_sample!(i16, SampleFormat::I16);
impl_sample!(i32, SampleFormat::I32);
impl_sample!(i64, SampleFormat::I64);
impl_sample!(u8, SampleFormat::U8);
impl_sample!(u16, SampleFormat::U16);
impl_sample!(u32, SampleFormat::U32);
impl_sample!(u64, SampleFormat::U64);

// 跨类型转换：f32 <-> 整数（线性量化）。`soundcraft-playback` 用到的两条路径：
//   输入 `f32::from_sample(t)`（`f32: FromSample<T>`）与输出 `T::from_sample(f)`（`T: FromSample<f32>`）。
impl FromSample<i16> for f32 {
    fn from_sample_impl(s: i16) -> Self {
        s as f32 / i16::MAX as f32
    }
}
impl FromSample<f32> for i16 {
    fn from_sample_impl(s: f32) -> Self {
        (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
    }
}
impl FromSample<i32> for f32 {
    fn from_sample_impl(s: i32) -> Self {
        s as f32 / i32::MAX as f32
    }
}
impl FromSample<f32> for i32 {
    fn from_sample_impl(s: f32) -> Self {
        (s.clamp(-1.0, 1.0) * i32::MAX as f32).round() as i32
    }
}
impl FromSample<i8> for f32 {
    fn from_sample_impl(s: i8) -> Self {
        s as f32 / i8::MAX as f32
    }
}
impl FromSample<f32> for i8 {
    fn from_sample_impl(s: f32) -> Self {
        (s.clamp(-1.0, 1.0) * i8::MAX as f32).round() as i8
    }
}
