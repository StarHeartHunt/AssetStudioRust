export type FilterMode = 'Include' | 'Exclude' | 'RegexName' | 'RegexContainer'
export type SortColumn = 'Name' | 'Container' | 'Type' | 'PathId' | 'Size'
export type ColorTheme = 'system' | 'light' | 'dark'
export type SpriteMaskMode = 'Off' | 'On' | 'Preview' | 'MaskOnly'
export type ImageFormat = 'Bmp' | 'Png' | 'Jpeg' | 'Tga' | 'Webp'
export type AssetGroupOption
  = | 'TypeName'
    | 'ContainerPath'
    | 'ContainerPathFull'
    | 'SourceFileName'
    | 'SceneHierarchy'
    | 'DoNotGroup'
export type FilenameFormat = 'AssetName' | 'AssetNamePathId' | 'PathId' | 'AssetNameHash'

export interface SessionOverview {
  product_name: string
  unity_version: string
  target_platform: string
  is_tuanjie: boolean
  file_count: number
  asset_count: number
  available_types: string[]
  has_live2d_models: boolean
}

export interface AssetItemDto {
  id: number
  file_index: number
  path_id: number
  name: string
  container: string
  type_string: string
  class_id: number
  full_size: number
  source_file: string
  original_path: string | null
  tree_node_id: number | null
  tree_node_path: string
  is_live2d_model: boolean
  array_layer: number | null
}

export interface SceneTreeNodeDto {
  id: number
  parent_id: number | null
  name: string
  full_path: string
  file_index: number
  game_object_path_id: number | null
  has_mesh: boolean
  children: number[]
}

export interface SceneHierarchyPayload {
  roots: number[]
  nodes: SceneTreeNodeDto[]
}

export interface ClassStructureDto {
  id: number
  unity_version: string
  type_id: number
  type_name: string
  structure: string
}

export interface MeshPreviewData {
  name: string
  positions: number[]
  normals: number[]
  smooth_normals: number[]
  colors: number[]
  uvs: number[]
  indices: number[]
  submeshes: Array<{ index_start: number, index_count: number }>
  bbox_min: [number, number, number]
  bbox_max: [number, number, number]
  vertex_count: number
  triangle_count: number
  has_mesh_normals: boolean
  has_vertex_colors: boolean
}

export interface AudioInfo {
  sample_rate: number
  channels: number
  bits_per_sample: number
  length_sec: number
  compression_format: string
  sound_type: string
  extension: string
  can_convert_wav: boolean
  loop_start_ms: number | null
  loop_end_ms: number | null
}

export interface CubismMocInfo {
  model_name: string
  sdk_version: string
  canvas_width: number
  canvas_height: number
  central_pos_x: number
  central_pos_y: number
  pixel_per_unit: number
  param_count: number
  part_count: number
  param_names: string[]
  part_names: string[]
  container_path: string
}

export type PreviewPayload
  = | { kind: 'None', message: string, info_lines: string[] }
    | {
      kind: 'Image'
      png_base64: string
      width: number
      height: number
      info_lines: string[]
      status_hint: string
      is_sprite: boolean
      has_alpha_mask: boolean
      parent_texture_asset_id: number | null
    }
    | { kind: 'Mesh', mesh: MeshPreviewData, info_lines: string[] }
    | {
      kind: 'Audio'
      audio_base64: string
      mime_type: string
      info: AudioInfo
      info_lines: string[]
    }
    | { kind: 'Text', content: string, language: string, info_lines: string[] }
    | { kind: 'Font', font_base64: string, format: string, name: string }
    | { kind: 'Live2D', info: CubismMocInfo, info_lines: string[] }

export interface StudioOptions {
  display_all: boolean
  build_tree_structure: boolean
  parse_by_typetree: boolean
  mesh_pre_processing: boolean
  decompress_to_disk: boolean
  custom_cache_path: string | null
}

export interface FbxSettings {
  euler_filter: boolean
  filter_precision: number
  export_all_nodes: boolean
  export_skins: boolean
  export_animations: boolean
  export_blend_shape: boolean
  dump_materials: boolean
  cast_to_bone: boolean
  bone_size: number
  scale_factor: number
  fbx_format: number
  fbx_version_index: number
  export_all_uvs_as_diffuse_maps: boolean
  uv_bindings: Record<number, number>
}

export interface Live2DOptions {
  model_group_option: 'ContainerPath' | 'SourceFileName' | 'ModelName'
  motion_mode: 'MonoBehaviour' | 'AnimationClipV2'
  force_bezier: boolean
  search_by_filename: boolean
  filter_textures: boolean
}

export interface ExportOptions {
  asset_group_option: AssetGroupOption
  filename_format: FilenameFormat
  restore_extension_name: boolean
  overwrite_existing_files: boolean
  open_after_export: boolean
  parallel_export: boolean
  parallel_export_count: number
  convert_audio: boolean
  raw_byte_array_from_mono: boolean
  convert_texture: boolean
  image_format: ImageFormat
  export_sprite_with_mask: boolean
  keep_sprite_size: boolean
  fbx_settings: FbxSettings
  live2d_options: Live2DOptions
}

export interface GameOptions {
  custom_unity_version: string | null
  custom_block_info_compression: string
  custom_block_compression: string
  tuanjie_mesh_parsing_mode: 'Auto' | 'Tuanjie' | 'Unity'
}

export interface ExportSummary {
  exported: number
  skipped: number
  failed: number
  errors: string[]
}

export interface LogEntry {
  level: 'Debug' | 'Info' | 'Warning' | 'Error'
  message: string
}

export type AssetStudioApi = Omit<import('../../electron/preload').AssetStudioApi, 'isWeb'> & {
  isWeb?: boolean
  registerDroppedTransfer?: (dataTransfer: DataTransfer) => Promise<string[]>
}

declare global {
  interface Window {
    assetStudio: AssetStudioApi
  }
}
