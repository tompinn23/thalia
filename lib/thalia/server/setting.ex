defmodule Thalia.Server.Setting do
  @moduledoc """
  One server setting, for the admin settings forms. Renders as the API's
  `SettingEntry` schema.

    * `type` - `:string`, `:int`, `:bool`, or `:origins` (a comma-separated list)
    * `value` - what the settings file sets; nil when it doesn't (`default_value` applies)
    * `source` - `:default`, `:file`, or `:locked` (set at startup, can't be changed here)
    * `restart` - changes take effect after a restart
    * `pending_restart` - the file holds a value the running server isn't using yet
  """

  @type group :: :server | :playback | :thumbnails | :security

  @type t :: %__MODULE__{
          key: String.t(),
          group: group(),
          label: String.t(),
          help: String.t(),
          type: :string | :int | :bool | :origins,
          default_value: String.t() | nil,
          restart: boolean(),
          min: integer() | nil,
          max: integer() | nil,
          value: String.t() | nil,
          source: :default | :file | :locked,
          pending_restart: boolean()
        }

  defstruct key: "",
            group: :server,
            label: "",
            help: "",
            type: :string,
            default_value: nil,
            restart: false,
            min: nil,
            max: nil,
            value: nil,
            source: :default,
            pending_restart: false
end
