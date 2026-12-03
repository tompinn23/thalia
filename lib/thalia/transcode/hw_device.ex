defmodule Thalia.Transcode.HwDevice do
  @moduledoc """
  A GPU that frames can live on between decoding and encoding. The ffmpeg device is always
  named `gpu`, so filters and `-filter_hw_device` refer to it the same way for each.
  """

  @type t :: :cuda | :qsv | :vaapi
  @type kind :: :software | :nvenc | :qsv | :amf | :vaapi

  @doc """
  The device a hardware encoder takes frames from; nil when its frames come from system memory.
  AMF takes D3D11 frames, which no filter here produces: it encodes from system memory.
  """
  @spec for_encoder(kind()) :: t() | nil
  def for_encoder(:nvenc), do: :cuda
  def for_encoder(:qsv), do: :qsv
  def for_encoder(:vaapi), do: :vaapi
  def for_encoder(kind) when kind in [:amf, :software], do: nil

  @doc """
  The device frames must be uploaded to for this encoder, when they're in system memory; nil
  for encoders that take them from there (software, AMF) or from CUDA frames as they come.
  """
  @spec upload_target(kind()) :: t() | nil
  def upload_target(:vaapi), do: :vaapi
  def upload_target(:qsv), do: :qsv
  def upload_target(_kind), do: nil

  @doc """
  Creates the device: global options, before any `-i`. Quick Sync sits on D3D11 on Windows and
  on VAAPI on Linux; `vaapi_device` is the DRM render node.
  """
  @spec init_args(t(), boolean(), String.t()) :: [String.t()]
  def init_args(:cuda, _windows, _vaapi_device), do: ["-init_hw_device", "cuda=gpu"]

  def init_args(:qsv, true, _vaapi_device),
    do: ["-init_hw_device", "d3d11va=dx", "-init_hw_device", "qsv=gpu@dx"]

  def init_args(:qsv, false, vaapi_device),
    do: ["-init_hw_device", "vaapi=va:" <> vaapi_device, "-init_hw_device", "qsv=gpu@va"]

  def init_args(:vaapi, _windows, vaapi_device),
    do: ["-init_hw_device", "vaapi=gpu:" <> vaapi_device]

  @doc """
  Decodes stream `stream` on the device, keeping the frames there: input options, before its
  `-i`. CUDA and VAAPI are hwaccels of FFmpeg's own decoders; Quick Sync isn't, and has a
  decoder per codec instead (`hevc_qsv`), picked for this stream only.
  """
  @spec decode_args(t(), String.t(), non_neg_integer()) :: [String.t()]
  def decode_args(device, codec, stream) do
    name = Atom.to_string(device)
    hwaccel = ["-hwaccel", name, "-hwaccel_device", "gpu", "-hwaccel_output_format", name]
    if device == :qsv, do: hwaccel ++ ["-c:#{stream}", qsv_decoder(codec)], else: hwaccel
  end

  defp qsv_decoder("mpeg2video"), do: "mpeg2_qsv"
  defp qsv_decoder(codec), do: codec <> "_qsv"

  @doc "The system-memory format frames of this bit depth come back from a GPU in."
  @spec download_format(pos_integer()) :: String.t()
  def download_format(bit_depth) when bit_depth > 8, do: "p010le"
  def download_format(_bit_depth), do: "nv12"
end
