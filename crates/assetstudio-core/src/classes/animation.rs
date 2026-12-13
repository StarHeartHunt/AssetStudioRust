use crate::classes::base::{BehaviourBase, ComponentBase, NamedObjectBase};
use crate::classes::container::StreamingInfo;
use crate::classes::packed::{PackedFloatVector, PackedIntVector, PackedQuatVector};
use crate::classes::PPtr;
use crate::error::Result;
use crate::io::{EndianReader, EndianType};
use crate::math::{AABB, Quaternion, Vector3, Vector4};
use crate::serialized::ObjectReader;
use crate::typetree::helper::read_type_value;
use crate::unity_version::UnityVersion;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Animation {
    pub game_object: PPtr,
    pub default_clip: PPtr,
    pub animations: Vec<PPtr>,
}

impl Animation {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let comp = ComponentBase::read(reader)?;
        if reader.version.ge_tuple2(1, 5) {
            let _enabled = reader.read_u8()?;
            if reader.version.ge_tuple2(2, 1) {
                reader.align4();
            }
        }
        let default_clip = PPtr::read(reader)?;
        let cnt = reader.read_checked_count(4)?;
        let mut animations = Vec::with_capacity(cnt);
        for _ in 0..cnt {
            if reader.version.lt_tuple2(1, 5) {
                let _name = reader.read_aligned_string()?;
            }
            animations.push(PPtr::read(reader)?);
        }
        Ok(Self {
            game_object: comp.game_object,
            default_clip,
            animations,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Keyframe<T> {
    pub time: f32,
    pub value: T,
    pub in_slope: T,
    pub out_slope: T,
    pub weighted_mode: i32,
    pub in_weight: T,
    pub out_weight: T,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnimationCurve<T> {
    pub curve: Vec<Keyframe<T>>,
    pub pre_infinity: i32,
    pub post_infinity: i32,
    pub rotation_order: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuaternionCurve {
    pub curve: AnimationCurve<Quaternion>,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Vector3Curve {
    pub curve: AnimationCurve<Vector3>,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FloatCurve {
    pub curve: AnimationCurve<f32>,
    pub attribute: String,
    pub path: String,
    pub class_id: i32,
    pub script: PPtr,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompressedAnimationCurve {
    pub path: String,
    pub times: PackedIntVector,
    pub values: PackedQuatVector,
    pub slopes: PackedFloatVector,
    pub pre_infinity: i32,
    pub post_infinity: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Xform {
    pub t: Vector3,
    pub q: Quaternion,
    pub s: Vector3,
}

impl Xform {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let t = if reader.version.ge_tuple2(5, 4) {
            reader.read_vec3()?
        } else {
            reader.read_vec4()?.to_vec3()
        };
        let q = reader.read_quat()?;
        let s = if reader.version.ge_tuple2(5, 4) {
            reader.read_vec3()?
        } else {
            reader.read_vec4()?.to_vec3()
        };
        Ok(Self { t, q, s })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamedClip {
    pub data: Vec<u32>,
    pub curve_count: u32,
}

#[derive(Debug, Clone)]
pub struct StreamedKey {
    pub index: i32,
    pub coeff: [f32; 4],
    pub in_slope: f32,
    pub out_slope: f32,
    pub value: f32,
}

impl StreamedKey {
    /// Computes the incoming slope at `rhs` across interval `dx` matching Unity/AssetStudioMod.
    pub fn calculate_next_in_slope(&self, dx: f32, rhs: &Self) -> f32 {
        if self.coeff[0] == 0.0 && self.coeff[1] == 0.0 && self.coeff[2] == 0.0 {
            return f32::INFINITY;
        }
        let dx = dx.max(0.0001);
        let dy = rhs.value - self.value;
        let inv_dx2 = 1.0 / (dx * dx);
        let d1 = self.out_slope * dx;
        let d2 = dy + dy + dy - d1 - d1 - self.coeff[1] / inv_dx2;
        d2 / dx
    }
}

#[derive(Debug, Clone)]
pub struct StreamedFrame {
    pub time: f32,
    pub key_list: Vec<StreamedKey>,
}

impl StreamedClip {
    pub fn read_frames(&self) -> Vec<StreamedFrame> {
        let mut bytes = Vec::with_capacity(self.data.len() * 4);
        for &w in &self.data {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let mut r = EndianReader::from_bytes(bytes, EndianType::LittleEndian);
        let mut frames = Vec::new();
        while r.remaining() >= 8 {
            let Ok(time) = r.read_f32() else { break };
            let Ok(num_keys) = r.read_i32() else { break };
            if num_keys < 0 || (num_keys as u64) * 20 > r.remaining() {
                break;
            }
            let mut key_list = Vec::with_capacity(num_keys as usize);
            for _ in 0..num_keys {
                let index = r.read_i32().unwrap_or(0);
                let c0 = r.read_f32().unwrap_or(0.0);
                let c1 = r.read_f32().unwrap_or(0.0);
                let c2 = r.read_f32().unwrap_or(0.0);
                let c3 = r.read_f32().unwrap_or(0.0);
                key_list.push(StreamedKey {
                    index,
                    coeff: [c0, c1, c2, c3],
                    in_slope: 0.0,
                    out_slope: c2,
                    value: c3,
                });
            }
            frames.push(StreamedFrame { time, key_list });
        }
        for frame_idx in 2..frames.len().saturating_sub(1) {
            let frame_time = frames[frame_idx].time;
            let key_count = frames[frame_idx].key_list.len();
            for k_idx in 0..key_count {
                let cur_key = frames[frame_idx].key_list[k_idx].clone();
                let mut computed = None;
                for prev_idx in (0..frame_idx).rev() {
                    if let Some(prev_key) = frames[prev_idx]
                        .key_list
                        .iter()
                        .find(|k| k.index == cur_key.index)
                    {
                        computed = Some(
                            prev_key
                                .calculate_next_in_slope(frame_time - frames[prev_idx].time, &cur_key),
                        );
                        break;
                    }
                }
                if let Some(in_slope) = computed {
                    frames[frame_idx].key_list[k_idx].in_slope = in_slope;
                }
            }
        }
        frames
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DenseClip {
    pub frame_count: i32,
    pub curve_count: u32,
    pub sample_rate: f32,
    pub begin_time: f32,
    pub sample_array: Vec<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConstantClip {
    pub data: Vec<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ValueConstant {
    pub id: u32,
    pub type_id: u32,
    pub val_type: u32,
    pub index: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Clip {
    pub streamed_clip: StreamedClip,
    pub dense_clip: DenseClip,
    pub constant_clip: ConstantClip,
    pub binding: Vec<ValueConstant>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClipMuscleConstant {
    pub clip: Clip,
    pub start_time: f32,
    pub stop_time: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GenericBinding {
    pub path: u32,
    pub attribute: u32,
    pub script: PPtr,
    pub type_id: i32,
    pub custom_type: u8,
    pub is_pptr_curve: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnimationClipBindingConstant {
    pub generic_bindings: Vec<GenericBinding>,
    pub pptr_curve_mapping: Vec<PPtr>,
}

impl AnimationClipBindingConstant {
    pub fn find_binding(&self, index: usize) -> Option<&GenericBinding> {
        let mut curves = 0usize;
        for b in &self.generic_bindings {
            if b.type_id == crate::class_id::ClassIDType::Transform as i32 {
                match b.attribute {
                    1 | 3 | 4 => curves += 3,
                    2 => curves += 4,
                    _ => curves += 1,
                }
            } else {
                curves += 1;
            }
            if curves > index {
                return Some(b);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnimationClip {
    pub name: String,
    pub legacy: bool,
    pub compressed: bool,
    pub rotation_curves: Vec<QuaternionCurve>,
    pub compressed_rotation_curves: Vec<CompressedAnimationCurve>,
    pub euler_curves: Vec<Vector3Curve>,
    pub position_curves: Vec<Vector3Curve>,
    pub scale_curves: Vec<Vector3Curve>,
    pub float_curves: Vec<FloatCurve>,
    pub sample_rate: f32,
    pub wrap_mode: i32,
    pub bounds: AABB,
    pub muscle_clip: ClipMuscleConstant,
    pub clip_binding_constant: AnimationClipBindingConstant,
}

fn read_curve_f32(r: &mut ObjectReader) -> Result<AnimationCurve<f32>> {
    let cnt = r.read_checked_count(16)?;
    let mut curve = Vec::with_capacity(cnt);
    for _ in 0..cnt {
        let time = r.read_f32()?;
        let value = r.read_f32()?;
        let in_slope = r.read_f32()?;
        let out_slope = r.read_f32()?;
        let (weighted_mode, in_weight, out_weight) = if r.version.ge_major(2018) {
            (r.read_i32()?, r.read_f32()?, r.read_f32()?)
        } else {
            (0, 0.0, 0.0)
        };
        curve.push(Keyframe {
            time,
            value,
            in_slope,
            out_slope,
            weighted_mode,
            in_weight,
            out_weight,
        });
    }
    let pre_infinity = r.read_i32()?;
    let post_infinity = r.read_i32()?;
    let rotation_order = if r.version.ge_tuple2(5, 3) {
        r.read_i32()?
    } else {
        4
    };
    Ok(AnimationCurve {
        curve,
        pre_infinity,
        post_infinity,
        rotation_order,
    })
}

fn read_curve_vec3(r: &mut ObjectReader) -> Result<AnimationCurve<Vector3>> {
    let cnt = r.read_checked_count(40)?;
    let mut curve = Vec::with_capacity(cnt);
    for _ in 0..cnt {
        let time = r.read_f32()?;
        let value = r.read_vec3()?;
        let in_slope = r.read_vec3()?;
        let out_slope = r.read_vec3()?;
        let (weighted_mode, in_weight, out_weight) = if r.version.ge_major(2018) {
            (r.read_i32()?, r.read_vec3()?, r.read_vec3()?)
        } else {
            (0, Vector3::ZERO, Vector3::ZERO)
        };
        curve.push(Keyframe {
            time,
            value,
            in_slope,
            out_slope,
            weighted_mode,
            in_weight,
            out_weight,
        });
    }
    let pre_infinity = r.read_i32()?;
    let post_infinity = r.read_i32()?;
    let rotation_order = if r.version.ge_tuple2(5, 3) {
        r.read_i32()?
    } else {
        4
    };
    Ok(AnimationCurve {
        curve,
        pre_infinity,
        post_infinity,
        rotation_order,
    })
}

fn read_curve_quat(r: &mut ObjectReader) -> Result<AnimationCurve<Quaternion>> {
    let cnt = r.read_checked_count(52)?;
    let mut curve = Vec::with_capacity(cnt);
    for _ in 0..cnt {
        let time = r.read_f32()?;
        let value = r.read_quat()?;
        let in_slope = r.read_quat()?;
        let out_slope = r.read_quat()?;
        let (weighted_mode, in_weight, out_weight) = if r.version.ge_major(2018) {
            (r.read_i32()?, r.read_quat()?, r.read_quat()?)
        } else {
            (0, Quaternion::IDENTITY, Quaternion::IDENTITY)
        };
        curve.push(Keyframe {
            time,
            value,
            in_slope,
            out_slope,
            weighted_mode,
            in_weight,
            out_weight,
        });
    }
    let pre_infinity = r.read_i32()?;
    let post_infinity = r.read_i32()?;
    let rotation_order = if r.version.ge_tuple2(5, 3) {
        r.read_i32()?
    } else {
        4
    };
    Ok(AnimationCurve {
        curve,
        pre_infinity,
        post_infinity,
        rotation_order,
    })
}

fn read_vec3_curves(r: &mut ObjectReader) -> Result<Vec<Vector3Curve>> {
    let cnt = r.read_checked_count(12)?;
    let mut out = Vec::with_capacity(cnt);
    for _ in 0..cnt {
        out.push(Vector3Curve {
            curve: read_curve_vec3(r)?,
            path: r.read_aligned_string()?,
        });
    }
    Ok(out)
}

fn skip_hand_pose(r: &mut ObjectReader) -> Result<()> {
    let _ = Xform::read(r)?;
    let _ = r.read_f32_array()?;
    r.skip(16)?;
    Ok(())
}

fn skip_human_pose(r: &mut ObjectReader) -> Result<()> {
    let _ = Xform::read(r)?;
    if r.version.ge_tuple2(5, 4) {
        let _ = r.read_vec3()?;
    } else {
        let _ = r.read_vec4()?;
    }
    let _ = r.read_vec4()?;
    let goal_cnt = r.read_checked_count(16)?;
    for _ in 0..goal_cnt {
        let _ = Xform::read(r)?;
        let _wt = r.read_f32()?;
        let _wr = r.read_f32()?;
        if r.version.ge_major(5) {
            if r.version.ge_tuple2(5, 4) {
                let _ = r.read_vec3()?;
            } else {
                let _ = r.read_vec4()?;
            }
            let _ = r.read_f32()?;
        }
    }
    skip_hand_pose(r)?;
    skip_hand_pose(r)?;
    let _ = r.read_f32_array()?;
    if r.version.ge_tuple2(5, 2) {
        let tdof_cnt = r.read_checked_count(12)?;
        let elem = if r.version.ge_tuple2(5, 4) { 12 } else { 16 };
        r.skip((tdof_cnt * elem) as u64)?;
    }
    Ok(())
}

fn read_clip_muscle_constant(r: &mut ObjectReader) -> Result<ClipMuscleConstant> {
    skip_human_pose(r)?;
    let _start_x = Xform::read(r)?;
    if r.version.ge_tuple2(5, 5) {
        let _stop_x = Xform::read(r)?;
    }
    let _left_foot = Xform::read(r)?;
    let _right_foot = Xform::read(r)?;
    if r.version.lt_major(5) {
        let _ms = Xform::read(r)?;
        let _me = Xform::read(r)?;
    }
    if r.version.ge_tuple2(5, 4) {
        let _ = r.read_vec3()?;
    } else {
        let _ = r.read_vec4()?;
    }

    // OffsetPtr(Clip)
    let sc_data = r.read_u32_array()?;
    let sc_curve_count = if r.version.in_range_3_1((2022, 3, 19), 2023)
        || r.version.ge_tuple3(2023, 2, 8)
    {
        let cc = r.read_u16()? as u32;
        let _dc = r.read_u16()?;
        cc
    } else {
        r.read_u32()?
    };
    let streamed_clip = StreamedClip {
        data: sc_data,
        curve_count: sc_curve_count,
    };

    let dense_clip = DenseClip {
        frame_count: r.read_i32()?,
        curve_count: r.read_u32()?,
        sample_rate: r.read_f32()?,
        begin_time: r.read_f32()?,
        sample_array: r.read_f32_array()?,
    };

    let constant_clip = if r.version.ge_tuple2(4, 3) {
        ConstantClip {
            data: r.read_f32_array()?,
        }
    } else {
        ConstantClip::default()
    };

    let mut binding = Vec::new();
    if r.version.lt_tuple2(2018, 3) {
        let b_cnt = r.read_checked_count(12)?;
        binding.reserve(b_cnt);
        for _ in 0..b_cnt {
            let id = r.read_u32()?;
            let type_id = if r.version.lt_tuple2(5, 5) {
                r.read_u32()?
            } else {
                0
            };
            let val_type = r.read_u32()?;
            let index = r.read_u32()?;
            binding.push(ValueConstant {
                id,
                type_id,
                val_type,
                index,
            });
        }
    }

    if r.version.is_tuanjie() && r.version.ge_tuple4(2022, 3, 48, 3) {
        // Skip Tuanjie ACLClip
        r.skip(12)?;
        if r.version.ge_tuple3(2022, 3, 55) {
            let _ = r.read_u32()?;
        }
        if r.version.ge_tuple4(2022, 3, 62, 8) {
            let _ = r.read_f32()?;
        }
        let _tracks = r.read_byte_array()?;
        if r.version.ge_tuple3(2022, 3, 61) {
            r.align4();
        }
        let _map = r.read_u32_array()?;
        if r.version.gt_tuple3(2022, 3, 55)
            || (r.version.eq_tuple3(2022, 3, 55) && r.version.build >= 4)
        {
            let _fast = r.read_bool()?;
            if r.version.ge_tuple3(2022, 3, 61) {
                r.align4();
            }
        }
    }

    let start_time = r.read_f32()?;
    let stop_time = r.read_f32()?;
    let _orient_y = r.read_f32()?;
    let _level = r.read_f32()?;
    let _cycle = r.read_f32()?;
    let _avg_ang = r.read_f32()?;
    let _idx_arr = r.read_i32_array()?;
    if r.version.lt_tuple2(4, 3) {
        let _add_arr = r.read_i32_array()?;
    }
    let vd_cnt = r.read_checked_count(8)?;
    r.skip((vd_cnt * 8) as u64)?;
    if r.version.ge_tuple2(5, 3) {
        let _ref_pose = r.read_f32_array()?;
    }

    let _mirror = r.read_bool()?;
    if r.version.is_tuanjie() && r.version.ge_tuple4(2022, 3, 62, 8) {
        let _lock = r.read_bool()?;
    }
    if r.version.ge_tuple2(4, 3) {
        let _loop_time = r.read_bool()?;
    }
    let _ = r.read_bool()?;
    let _ = r.read_bool()?;
    let _ = r.read_bool()?;
    let _ = r.read_bool()?;
    if r.version.ge_tuple2(5, 5) {
        let _ = r.read_bool()?;
    }
    let _ = r.read_bool()?;
    let _ = r.read_bool()?;
    let _ = r.read_bool()?;
    let _ = r.read_bool()?;
    if r.version.is_tuanjie() && r.version.ge_tuple4(2022, 3, 62, 13) {
        r.align4();
        let _ = r.read_i32()?;
        let _ = r.read_i32()?;
    }
    r.align4();

    Ok(ClipMuscleConstant {
        clip: Clip {
            streamed_clip,
            dense_clip,
            constant_clip,
            binding,
        },
        start_time,
        stop_time,
    })
}

impl AnimationClip {
    pub fn read(reader: &mut ObjectReader, parse_by_typetree: bool) -> Result<Self> {
        if parse_by_typetree {
            if let Some(tt) = reader
                .serialized_type
                .as_ref()
                .and_then(|s| s.type_tree.clone())
            {
                reader.reset();
                if let Ok(val) = read_type_value(&tt, &mut reader.reader, &reader.version) {
                    if let Some(clip) = Self::from_json(&val, &reader.version) {
                        return Ok(clip);
                    }
                }
            }
        }
        Self::read_binary(reader)
    }

    fn from_json(v: &serde_json::Value, version: &UnityVersion) -> Option<Self> {
        let name = v.get("m_Name")?.as_str()?.to_string();
        let legacy = if version.ge_major(5) {
            v.get("m_Legacy").and_then(|x| x.as_bool()).unwrap_or(false)
        } else if version.ge_major(4) {
            v.get("m_AnimationType")
                .and_then(|x| x.as_i64())
                .unwrap_or(1)
                == 1
        } else {
            true
        };
        let sample_rate = v
            .get("m_SampleRate")
            .and_then(|x| x.as_f64())
            .unwrap_or(30.0) as f32;

        // Parse muscle clip & generic bindings if present
        let mut muscle_clip = ClipMuscleConstant::default();
        if let Some(mc) = v.get("m_MuscleClip") {
            muscle_clip.start_time =
                mc.get("m_StartTime").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
            muscle_clip.stop_time =
                mc.get("m_StopTime").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
            let clip_obj = mc
                .get("m_Clip")
                .and_then(|c| c.get("data").or(Some(c)));
            if let Some(co) = clip_obj {
                if let Some(sc) = co.get("m_StreamedClip") {
                    muscle_clip.clip.streamed_clip.curve_count = sc
                        .get("curveCount")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0)
                        as u32;
                    if let Some(arr) = sc.get("data").and_then(|x| x.as_array()) {
                        muscle_clip.clip.streamed_clip.data = arr
                            .iter()
                            .filter_map(|x| x.as_u64().map(|n| n as u32))
                            .collect();
                    }
                }
                if let Some(dc) = co.get("m_DenseClip") {
                    muscle_clip.clip.dense_clip.frame_count = dc
                        .get("m_FrameCount")
                        .and_then(|x| x.as_i64())
                        .unwrap_or(0)
                        as i32;
                    muscle_clip.clip.dense_clip.curve_count = dc
                        .get("m_CurveCount")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0)
                        as u32;
                    muscle_clip.clip.dense_clip.sample_rate = dc
                        .get("m_SampleRate")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(30.0)
                        as f32;
                    muscle_clip.clip.dense_clip.begin_time = dc
                        .get("m_BeginTime")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0)
                        as f32;
                    if let Some(arr) = dc.get("m_SampleArray").and_then(|x| x.as_array()) {
                        muscle_clip.clip.dense_clip.sample_array = arr
                            .iter()
                            .filter_map(|x| x.as_f64().map(|f| f as f32))
                            .collect();
                    }
                }
                if let Some(cc) = co.get("m_ConstantClip") {
                    if let Some(arr) = cc.get("data").and_then(|x| x.as_array()) {
                        muscle_clip.clip.constant_clip.data = arr
                            .iter()
                            .filter_map(|x| x.as_f64().map(|f| f as f32))
                            .collect();
                    }
                }
            }
        }

        let mut clip_binding_constant = AnimationClipBindingConstant::default();
        if let Some(bc) = v.get("m_ClipBindingConstant") {
            if let Some(arr) = bc.get("genericBindings").and_then(|x| x.as_array()) {
                for g in arr {
                    clip_binding_constant.generic_bindings.push(GenericBinding {
                        path: g.get("path").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                        attribute: g.get("attribute").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                        script: g.get("script").map(PPtr::from_json).unwrap_or_default(),
                        type_id: g.get("typeID").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                        custom_type: g.get("customType").and_then(|x| x.as_u64()).unwrap_or(0)
                            as u8,
                        is_pptr_curve: g.get("isPPtrCurve").and_then(|x| x.as_u64()).unwrap_or(0)
                            as u8,
                    });
                }
            }
            if let Some(arr) = bc.get("pptrCurveMapping").and_then(|x| x.as_array()) {
                clip_binding_constant.pptr_curve_mapping =
                    arr.iter().map(PPtr::from_json).collect();
            }
        }

        // Only accept TypeTree fast path when non-legacy (legacy curves have rich nested keyframes handled in binary path)
        if legacy {
            return None;
        }

        Some(Self {
            name,
            legacy,
            compressed: v
                .get("m_Compressed")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            sample_rate,
            muscle_clip,
            clip_binding_constant,
            ..Default::default()
        })
    }

    fn read_binary(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        if reader.version.lt_major(2) {
            let cnt = reader.read_checked_count(8)?;
            for _ in 0..cnt {
                let _cid = reader.read_i32()?;
                let _p = PPtr::read(reader)?;
            }
            let ct = reader.read_checked_count(8)?;
            for _ in 0..ct {
                let _s = reader.read_aligned_string()?;
                let _cid = reader.read_i32()?;
                let _p = PPtr::read(reader)?;
            }
        }

        let legacy = if reader.version.ge_major(5) {
            reader.read_bool()?
        } else if reader.version.ge_major(4) {
            reader.read_i32()? == 1
        } else {
            true
        };

        let compressed = if reader.version.ge_tuple2(2, 6) {
            let c = reader.read_bool()?;
            if reader.version.ge_tuple2(4, 3) {
                let _hq = reader.read_bool()?;
            }
            reader.align4();
            c
        } else {
            false
        };

        let rot_cnt = reader.read_checked_count(12)?;
        let mut rotation_curves = Vec::with_capacity(rot_cnt);
        for _ in 0..rot_cnt {
            rotation_curves.push(QuaternionCurve {
                curve: read_curve_quat(reader)?,
                path: reader.read_aligned_string()?,
            });
        }

        let mut compressed_rotation_curves = Vec::new();
        if reader.version.ge_tuple2(2, 6) {
            let crc_cnt = reader.read_checked_count(12)?;
            compressed_rotation_curves.reserve(crc_cnt);
            for _ in 0..crc_cnt {
                compressed_rotation_curves.push(CompressedAnimationCurve {
                    path: reader.read_aligned_string()?,
                    times: PackedIntVector::read(reader)?,
                    values: PackedQuatVector::read(reader)?,
                    slopes: PackedFloatVector::read(reader)?,
                    pre_infinity: reader.read_i32()?,
                    post_infinity: reader.read_i32()?,
                });
            }
        }

        let mut euler_curves = Vec::new();
        let mut position_curves = Vec::new();
        let mut scale_curves = Vec::new();
        if !reader.version.is_tuanjie() {
            if reader.version.ge_tuple2(5, 3) {
                euler_curves = read_vec3_curves(reader)?;
            }
            position_curves = read_vec3_curves(reader)?;
            scale_curves = read_vec3_curves(reader)?;
        }

        let fc_cnt = reader.read_checked_count(12)?;
        let mut float_curves = Vec::with_capacity(fc_cnt);
        for _ in 0..fc_cnt {
            let curve = read_curve_f32(reader)?;
            let attribute = reader.read_aligned_string()?;
            let path = reader.read_aligned_string()?;
            let class_id = reader.read_i32()?;
            let script = if reader.version.ge_major(2) {
                PPtr::read(reader)?
            } else {
                PPtr::default()
            };
            if reader.version.ge_tuple2(2022, 2) {
                let _flags = reader.read_i32()?;
            }
            float_curves.push(FloatCurve {
                curve,
                attribute,
                path,
                class_id,
                script,
            });
        }

        if reader.version.ge_tuple2(4, 3) {
            let pc_cnt = reader.read_checked_count(4)?;
            for _ in 0..pc_cnt {
                let k_cnt = reader.read_checked_count(8)?;
                for _ in 0..k_cnt {
                    let _t = reader.read_f32()?;
                    let _v = PPtr::read(reader)?;
                }
                let _attr = reader.read_aligned_string()?;
                let _path = reader.read_aligned_string()?;
                let _cid = reader.read_i32()?;
                let _scr = PPtr::read(reader)?;
                if reader.version.ge_tuple2(2022, 2) {
                    let _flags = reader.read_i32()?;
                }
            }
        }

        if reader.version.ge_major(7000) {
            let dc_cnt = reader.read_checked_count(4)?;
            for _ in 0..dc_cnt {
                let k_cnt = reader.read_checked_count(8)?;
                for _ in 0..k_cnt {
                    let _t = reader.read_f32()?;
                    let _v = reader.read_i32()?;
                }
                let _attr = reader.read_aligned_string()?;
                let _path = reader.read_aligned_string()?;
                let _cid = reader.read_i32()?;
                let _scr = PPtr::read(reader)?;
                let _flags = reader.read_i32()?;
            }
        }

        let sample_rate = reader.read_f32()?;
        let wrap_mode = if reader.version.ge_tuple2(2, 6) {
            reader.read_i32()?
        } else {
            0
        };
        let bounds = if reader.version.ge_tuple2(3, 4) {
            reader.read_aabb()?
        } else {
            AABB::default()
        };

        let mut muscle_clip = ClipMuscleConstant::default();
        if reader.version.ge_major(4) {
            if reader.version.is_tuanjie() && reader.version.ge_tuple3(2022, 3, 61) {
                euler_curves = read_vec3_curves(reader)?;
                position_curves = read_vec3_curves(reader)?;
                scale_curves = read_vec3_curves(reader)?;
            }
            let muscle_clip_size = reader.read_u32()?;
            if !reader.version.is_tuanjie() || reader.version.ge_tuple3(2022, 3, 61) {
                if muscle_clip_size > 0 || !reader.version.is_tuanjie() {
                    muscle_clip = read_clip_muscle_constant(reader)?;
                }
                if reader.version.is_tuanjie() {
                    let _si = StreamingInfo::read(reader)?;
                }
            } else if muscle_clip_size > 0 {
                if !legacy {
                    let _ = reader.read_i32()?;
                    muscle_clip = read_clip_muscle_constant(reader)?;
                    let _si = StreamingInfo::read(reader)?;
                } else {
                    euler_curves = read_vec3_curves(reader)?;
                    position_curves = read_vec3_curves(reader)?;
                    scale_curves = read_vec3_curves(reader)?;
                }
            }
        }

        let mut clip_binding_constant = AnimationClipBindingConstant::default();
        if reader.version.ge_tuple2(4, 3) && reader.remaining() >= 4 {
            let gb_cnt = reader.read_checked_count(12)?;
            clip_binding_constant.generic_bindings.reserve(gb_cnt);
            for _ in 0..gb_cnt {
                let path = reader.read_u32()?;
                let attribute = reader.read_u32()?;
                let script = PPtr::read(reader)?;
                let type_id = if reader.version.ge_tuple2(5, 6) {
                    reader.read_i32()?
                } else {
                    reader.read_u16()? as i32
                };
                let custom_type = reader.read_u8()?;
                let is_pptr_curve = reader.read_u8()?;
                if reader.version.ge_tuple2(2022, 1) {
                    let _ = reader.read_u8()?;
                }
                if reader.version.ge_tuple2(2022, 2) {
                    let _ = reader.read_u8()?;
                }
                if reader.version.ge_tuple2(6000, 5) {
                    let _ = reader.read_u16()?;
                }
                reader.align4();
                clip_binding_constant.generic_bindings.push(GenericBinding {
                    path,
                    attribute,
                    script,
                    type_id,
                    custom_type,
                    is_pptr_curve,
                });
            }
            let pm_cnt = reader.read_checked_count(4)?;
            clip_binding_constant.pptr_curve_mapping.reserve(pm_cnt);
            for _ in 0..pm_cnt {
                clip_binding_constant
                    .pptr_curve_mapping
                    .push(PPtr::read(reader)?);
            }
        }

        Ok(Self {
            name: base.name,
            legacy,
            compressed,
            rotation_curves,
            compressed_rotation_curves,
            euler_curves,
            position_curves,
            scale_curves,
            float_curves,
            sample_rate,
            wrap_mode,
            bounds,
            muscle_clip,
            clip_binding_constant,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Animator {
    pub game_object: PPtr,
    pub avatar: PPtr,
    pub controller: PPtr,
    pub has_transform_hierarchy: bool,
}

impl Animator {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = BehaviourBase::read(reader)?;
        let avatar = PPtr::read(reader)?;
        let controller = PPtr::read(reader)?;
        let _culling_mode = reader.read_i32()?;
        if reader.version.ge_tuple2(4, 5) {
            let _update_mode = reader.read_i32()?;
        }
        if reader.version.is_tuanjie() && reader.version.ge_tuple4(2022, 3, 48, 7) {
            let _ = reader.read_i32()?;
            let _ = reader.read_f32()?;
        }
        let _apply_root_motion = reader.read_bool()?;
        if reader.version.eq_major(4) && reader.version.minor >= 5 {
            reader.align4();
        }
        if reader.version.ge_major(5) {
            let _lin_vel = reader.read_bool()?;
            if reader.version.ge_tuple2(2021, 2) {
                let _stab = reader.read_bool()?;
            }
            if reader.version.ge_tuple2(2023, 1) {
                let _anim_phys = reader.read_bool()?;
            }
            reader.align4();
        }
        if reader.version.lt_tuple2(4, 5) {
            let _anim_phys = reader.read_bool()?;
        }
        let has_transform_hierarchy = if reader.version.ge_tuple2(4, 3) {
            reader.read_bool()?
        } else {
            true
        };
        Ok(Self {
            game_object: base.component.game_object,
            avatar,
            controller,
            has_transform_hierarchy,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnimatorController {
    pub name: String,
    pub tos: Vec<(u32, String)>,
    pub animation_clips: Vec<PPtr>,
}

fn skip_value_array_constant(r: &mut ObjectReader) -> Result<()> {
    let cnt = r.read_checked_count(12)?;
    let stride = if r.version.lt_tuple2(5, 5) { 16 } else { 12 };
    r.skip((cnt * stride) as u64)
}

fn skip_transition_constant(r: &mut ObjectReader) -> Result<()> {
    let cond_cnt = r.read_checked_count(16)?;
    r.skip((cond_cnt * 16) as u64)?;
    if r.version.is_tuanjie() && r.version.ge_tuple4(2022, 3, 62, 2) {
        let _ = r.read_i32()?;
    }
    let _dest = r.read_u32()?;
    if r.version.ge_major(5) {
        let _fp = r.read_u32()?;
    }
    r.skip(16)?; // id, user_id, duration, offset
    if r.version.ge_major(5) {
        let _exit_time = r.read_f32()?;
        let _ = r.read_bool()?;
        let _ = r.read_bool()?;
        r.align4();
        let _ = r.read_i32()?;
        let _ = r.read_bool()?;
    } else {
        let _ = r.read_bool()?;
    }
    if r.version.ge_tuple2(4, 5) {
        let _ = r.read_bool()?;
    }
    if r.version.is_tuanjie() && r.version.in_range_4_4((2022, 3, 62, 8), (2022, 3, 62, 12)) {
        let _ = r.read_bool()?;
    }
    r.align4();
    if r.version.is_tuanjie() && r.version.ge_tuple4(2022, 3, 62, 12) {
        r.skip(12)?;
        let c1 = r.read_checked_count(28)?;
        r.skip((c1 * 28) as u64)?;
        let c2 = r.read_checked_count(28)?;
        r.skip((c2 * 28) as u64)?;
    }
    Ok(())
}

impl AnimatorController {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        if reader.version.ge_tuple2(6000, 4) {
            let _ = reader.read_bool()?;
            reader.align4();
        }
        let _controller_size = reader.read_u32()?;

        // Layers
        let layer_cnt = reader.read_checked_count(16)?;
        for _ in 0..layer_cnt {
            r_skip_layer(reader)?;
        }
        // StateMachines
        let sm_cnt = reader.read_checked_count(8)?;
        for _ in 0..sm_cnt {
            let st_cnt = reader.read_checked_count(4)?;
            for _ in 0..st_cnt {
                let tr_cnt = reader.read_checked_count(4)?;
                for _ in 0..tr_cnt {
                    skip_transition_constant(reader)?;
                }
                let _bt_idx = reader.read_i32_array()?;
                if reader.version.lt_tuple2(5, 2) {
                    let leaf_cnt = reader.read_checked_count(8)?;
                    for _ in 0..leaf_cnt {
                        let _ = reader.read_u32_array()?;
                        let _ = reader.read_u32()?;
                    }
                }
                let bt_cnt = reader.read_checked_count(4)?;
                for _ in 0..bt_cnt {
                    let node_cnt = reader.read_checked_count(4)?;
                    for _ in 0..node_cnt {
                        if reader.version.ge_tuple2(4, 1) {
                            let _ = reader.read_u32()?;
                        }
                        let _ = reader.read_u32()?;
                        if reader.version.ge_tuple2(4, 1) {
                            let _ = reader.read_u32()?;
                        }
                        let _ = reader.read_u32_array()?;
                        if reader.version.lt_tuple2(4, 1) {
                            let _ = reader.read_f32_array()?;
                        } else {
                            let _ = reader.read_f32_array()?; // Blend1d
                            // Blend2d
                            let _ = reader.read_vec2_array()?;
                            let _ = reader.read_f32_array()?;
                            let _ = reader.read_vec2_array()?;
                            let _ = reader.read_f32_array()?;
                            let _ = reader.read_u32_array_array()?;
                        }
                        if reader.version.ge_major(5) {
                            let _ = reader.read_u32_array()?;
                            let _ = reader.read_bool()?;
                            reader.align4();
                        }
                        let _clip_id = reader.read_u32()?;
                        if reader.version.in_range_3_1((4, 5, 2), 5) {
                            let _clip_idx = reader.read_u32()?;
                        }
                        let _dur = reader.read_f32()?;
                        if reader.version.ge_tuple3(4, 1, 3) {
                            let _cyc = reader.read_f32()?;
                            let _mir = reader.read_bool()?;
                            reader.align4();
                        }
                    }
                    if reader.version.lt_tuple2(4, 5) {
                        skip_value_array_constant(reader)?;
                    }
                }
                let _name_id = reader.read_u32()?;
                if reader.version.ge_tuple2(4, 3) {
                    let _path_id = reader.read_u32()?;
                }
                if reader.version.ge_major(5) {
                    let _full_path = reader.read_u32()?;
                }
                let _tag_id = reader.read_u32()?;
                if reader.version.ge_tuple2(5, 1) {
                    reader.skip(12)?;
                }
                if reader.version.ge_tuple2(2017, 2) {
                    let _ = reader.read_u32()?;
                }
                let _speed = reader.read_f32()?;
                if reader.version.ge_tuple2(4, 1) {
                    let _ = reader.read_f32()?;
                }
                if reader.version.is_tuanjie() && reader.version.ge_tuple4(2022, 3, 62, 2) {
                    let _ = reader.read_f32()?;
                }
                let _ = reader.read_bool()?;
                if reader.version.ge_major(5) {
                    let _ = reader.read_bool()?;
                }
                let _ = reader.read_bool()?;
                if reader.version.ge_tuple2(4, 1) {
                    let _ = reader.read_bool()?;
                }
                if reader.version.is_tuanjie() && reader.version.ge_tuple4(2022, 3, 62, 2) {
                    let _ = reader.read_bool()?;
                }
                reader.align4();
            }
            let any_tr = reader.read_checked_count(4)?;
            for _ in 0..any_tr {
                skip_transition_constant(reader)?;
            }
            if reader.version.ge_major(5) {
                let sel_cnt = reader.read_checked_count(4)?;
                for _ in 0..sel_cnt {
                    let str_cnt = reader.read_checked_count(4)?;
                    for _ in 0..str_cnt {
                        let _d = reader.read_u32()?;
                        let cc = reader.read_checked_count(16)?;
                        reader.skip((cc * 16) as u64)?;
                    }
                    let _fp = reader.read_u32()?;
                    let _ie = reader.read_bool()?;
                    reader.align4();
                }
            }
            let _def_st = reader.read_u32()?;
            let _mot_cnt = reader.read_u32()?;
            if reader.version.ge_tuple2(6000, 4) {
                let _ = reader.read_bool()?;
                reader.align4();
            }
        }
        // Values & DefaultValues
        skip_value_array_constant(reader)?;
        if reader.version.lt_tuple2(5, 5) {
            let _ = reader.read_bool_array()?;
            reader.align4();
            let _ = reader.read_i32_array()?;
            let _ = reader.read_f32_array()?;
        }
        if reader.version.lt_tuple2(4, 3) {
            let _ = reader.read_vec4_array()?;
        } else {
            let np = reader.read_checked_count(12)?;
            let ps = if reader.version.ge_tuple2(5, 4) { 12 } else { 16 };
            reader.skip((np * ps) as u64)?;
            let _ = reader.read_vec4_array()?;
            let ns = reader.read_checked_count(12)?;
            reader.skip((ns * ps) as u64)?;
            if reader.version.ge_tuple2(5, 5) {
                let _ = reader.read_f32_array()?;
                let _ = reader.read_i32_array()?;
                let _ = reader.read_bool_array()?;
                reader.align4();
                if reader.version.ge_tuple2(6000, 2) {
                    let ne = reader.read_checked_count(4)?;
                    let es = if reader.version.ge_tuple2(6000, 5) { 8 } else { 4 };
                    reader.skip((ne * es) as u64)?;
                }
            }
        }

        let tos_cnt = reader.read_checked_count(8)?;
        let mut tos = Vec::with_capacity(tos_cnt);
        for _ in 0..tos_cnt {
            let hash = reader.read_u32()?;
            let s = reader.read_aligned_string()?;
            tos.push((hash, s));
        }

        let clip_cnt = reader.read_checked_count(4)?;
        let mut animation_clips = Vec::with_capacity(clip_cnt);
        for _ in 0..clip_cnt {
            animation_clips.push(PPtr::read(reader)?);
        }

        Ok(Self {
            name: base.name,
            tos,
            animation_clips,
        })
    }
}

fn r_skip_layer(r: &mut ObjectReader) -> Result<()> {
    r.skip(8)?; // smIdx, smMotionSetIdx
    r.skip(if r.version.ge_tuple2(5, 2) { 12 } else { 8 })?; // HumanPoseMask
    let sm_cnt = r.read_checked_count(8)?;
    r.skip((sm_cnt * 8) as u64)?; // SkeletonMask
    r.skip(8)?; // binding, blendMode
    if r.version.ge_tuple2(4, 2) {
        let _ = r.read_f32()?;
    }
    let _ = r.read_bool()?;
    if r.version.ge_tuple2(4, 2) {
        let _ = r.read_bool()?;
    }
    r.align4();
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnimatorOverrideController {
    pub name: String,
    pub controller: PPtr,
    pub clips: Vec<(PPtr, PPtr)>,
}

impl AnimatorOverrideController {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let controller = PPtr::read(reader)?;
        let cnt = reader.read_checked_count(8)?;
        let mut clips = Vec::with_capacity(cnt);
        for _ in 0..cnt {
            clips.push((PPtr::read(reader)?, PPtr::read(reader)?));
        }
        Ok(Self {
            name: base.name,
            controller,
            clips,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Skeleton {
    pub node_parents: Vec<i32>,
    pub ids: Vec<u32>,
}

impl Skeleton {
    fn read(r: &mut ObjectReader) -> Result<Self> {
        let node_cnt = r.read_checked_count(8)?;
        let mut node_parents = Vec::with_capacity(node_cnt);
        for _ in 0..node_cnt {
            node_parents.push(r.read_i32()?);
            let _axes_id = r.read_i32()?;
        }
        let ids = r.read_u32_array()?;
        let axes_cnt = r.read_checked_count(32)?;
        let v_sz = if r.version.ge_tuple2(5, 4) { 12 } else { 16 };
        let axes_stride = 16 + 16 + v_sz + v_sz * 2 + 8;
        r.skip((axes_cnt * axes_stride) as u64)?;
        Ok(Self { node_parents, ids })
    }
}

fn read_skeleton_pose(r: &mut ObjectReader) -> Result<Vec<Xform>> {
    let cnt = r.read_checked_count(32)?;
    let mut out = Vec::with_capacity(cnt);
    for _ in 0..cnt {
        out.push(Xform::read(r)?);
    }
    Ok(out)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Avatar {
    pub name: String,
    pub avatar_skeleton: Skeleton,
    pub avatar_skeleton_pose: Vec<Xform>,
    pub default_pose: Vec<Xform>,
    pub skeleton_name_ids: Vec<u32>,
    pub tos: Vec<(u32, String)>,
}

impl Avatar {
    pub fn find_bone_path(&self, hash: u32) -> Option<&str> {
        self.tos
            .iter()
            .find(|(h, _)| *h == hash)
            .map(|(_, s)| s.as_str())
    }

    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let _avatar_size = reader.read_u32()?;
        let avatar_skeleton = Skeleton::read(reader)?;
        let avatar_skeleton_pose = read_skeleton_pose(reader)?;
        let (default_pose, skeleton_name_ids) = if reader.version.ge_tuple2(4, 3) {
            (read_skeleton_pose(reader)?, reader.read_u32_array()?)
        } else {
            (Vec::new(), Vec::new())
        };

        // Skip Human
        let _root_x = Xform::read(reader)?;
        let _h_skel = Skeleton::read(reader)?;
        let _h_pose = read_skeleton_pose(reader)?;
        let _lh = reader.read_i32_array()?;
        let _rh = reader.read_i32_array()?;
        if reader.version.lt_tuple2(2018, 2) {
            let handle_cnt = reader.read_checked_count(32)?;
            for _ in 0..handle_cnt {
                let _ = Xform::read(reader)?;
                reader.skip(8)?;
            }
            let col_cnt = reader.read_checked_count(32)?;
            for _ in 0..col_cnt {
                let _ = Xform::read(reader)?;
                reader.skip(32)?;
            }
        }
        let _ = reader.read_i32_array()?;
        let _ = reader.read_f32_array()?;
        if reader.version.lt_tuple2(2018, 2) {
            let _ = reader.read_i32_array()?;
        }
        reader.skip(32)?; // 8*f32
        let _ = reader.read_bool()?;
        let _ = reader.read_bool()?;
        if reader.version.ge_tuple2(5, 2) {
            let _ = reader.read_bool()?;
        }
        reader.align4();

        let _ = reader.read_i32_array()?;
        if reader.version.ge_tuple2(4, 3) {
            let _ = reader.read_i32_array()?;
        }
        let _ = reader.read_i32()?;
        let _ = Xform::read(reader)?;
        if reader.version.ge_tuple2(4, 3) {
            let _ = Skeleton::read(reader)?;
            let _ = read_skeleton_pose(reader)?;
            let _ = reader.read_i32_array()?;
        }

        let tos_cnt = reader.read_checked_count(8)?;
        let mut tos = Vec::with_capacity(tos_cnt);
        for _ in 0..tos_cnt {
            let h = reader.read_u32()?;
            let s = reader.read_aligned_string()?;
            tos.push((h, s));
        }

        let _ = Vector4::ZERO;
        Ok(Self {
            name: base.name,
            avatar_skeleton,
            avatar_skeleton_pose,
            default_pose,
            skeleton_name_ids,
            tos,
        })
    }
}
