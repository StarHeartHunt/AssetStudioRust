//! Exact pure-Rust SMOL-V decoder (ported from Aras Pranckevičius's smol-v / AssetStudioMod Smolv).
//! Decodes SMOL-V compressed shader binaries back into standard SPIR-V `u32` word streams.

const SPIRV_HEADER_MAGIC: u32 = 0x0723_0203;
const SMOL_HEADER_MAGIC: u32 = 0x534D_4F4C; // "SMOL"
const HEADER_SIZE: usize = 6 * 4;

const OP_NOP: u32 = 0;
const OP_UNDEF: u32 = 1;
const OP_SOURCE_CONTINUED: u32 = 2;
const OP_SOURCE: u32 = 3;
const OP_SOURCE_EXTENSION: u32 = 4;
const OP_STRING: u32 = 7;
const OP_LINE: u32 = 8;
const OP_EXTENSION: u32 = 10;
const OP_EXT_INST_IMPORT: u32 = 11;
const OP_VECTOR_SHUFFLE_COMPACT: u32 = 13;
const OP_MEMORY_MODEL: u32 = 14;
const OP_ENTRY_POINT: u32 = 15;
const OP_TYPE_POINTER: u32 = 32;
const OP_VARIABLE: u32 = 59;
const OP_LOAD: u32 = 61;
const OP_STORE: u32 = 62;
const OP_ACCESS_CHAIN: u32 = 65;
const OP_DECORATE: u32 = 71;
const OP_MEMBER_DECORATE: u32 = 72;
const OP_VECTOR_SHUFFLE: u32 = 79;
const OP_FNEGATE: u32 = 127;
const OP_FADD: u32 = 129;
const OP_FMUL: u32 = 133;
const OP_LABEL: u32 = 248;

#[derive(Clone, Copy)]
struct OpData {
    has_result: u8,
    has_type: u8,
    delta_from_result: i8,
    varrest: u8,
}

const fn op(has_result: u8, has_type: u8, delta_from_result: i8, varrest: u8) -> OpData {
    OpData {
        has_result,
        has_type,
        delta_from_result,
        varrest,
    }
}

/// Complete SMOL-V opcode metadata table for SPIR-V opcodes 0..=330.
const SPIRV_OP_DATA: [OpData; 331] = [
    op(0, 0, 0, 0),  // 0: Nop
    op(1, 1, 0, 0),  // 1: Undef
    op(0, 0, 0, 0),  // 2: SourceContinued
    op(0, 0, 0, 1),  // 3: Source
    op(0, 0, 0, 0),  // 4: SourceExtension
    op(0, 0, 0, 0),  // 5: Name
    op(0, 0, 0, 0),  // 6: MemberName
    op(0, 0, 0, 0),  // 7: String
    op(0, 0, 0, 1),  // 8: Line
    op(1, 1, 0, 0),  // 9
    op(0, 0, 0, 0),  // 10: Extension
    op(1, 0, 0, 0),  // 11: ExtInstImport
    op(1, 1, 0, 1),  // 12: ExtInst
    op(1, 1, 2, 1),  // 13: VectorShuffleCompact (SMOL-V)
    op(0, 0, 0, 1),  // 14: MemoryModel
    op(0, 0, 0, 1),  // 15: EntryPoint
    op(0, 0, 0, 1),  // 16: ExecutionMode
    op(0, 0, 0, 1),  // 17: Capability
    op(1, 1, 0, 0),  // 18
    op(1, 0, 0, 1),  // 19: TypeVoid
    op(1, 0, 0, 1),  // 20: TypeBool
    op(1, 0, 0, 1),  // 21: TypeInt
    op(1, 0, 0, 1),  // 22: TypeFloat
    op(1, 0, 0, 1),  // 23: TypeVector
    op(1, 0, 0, 1),  // 24: TypeMatrix
    op(1, 0, 0, 1),  // 25: TypeImage
    op(1, 0, 0, 1),  // 26: TypeSampler
    op(1, 0, 0, 1),  // 27: TypeSampledImage
    op(1, 0, 0, 1),  // 28: TypeArray
    op(1, 0, 0, 1),  // 29: TypeRuntimeArray
    op(1, 0, 0, 1),  // 30: TypeStruct
    op(1, 0, 0, 1),  // 31: TypeOpaque
    op(1, 0, 0, 1),  // 32: TypePointer
    op(1, 0, 0, 1),  // 33: TypeFunction
    op(1, 0, 0, 1),  // 34: TypeEvent
    op(1, 0, 0, 1),  // 35: TypeDeviceEvent
    op(1, 0, 0, 1),  // 36: TypeReserveId
    op(1, 0, 0, 1),  // 37: TypeQueue
    op(1, 0, 0, 1),  // 38: TypePipe
    op(0, 0, 0, 1),  // 39: TypeForwardPointer
    op(1, 1, 0, 0),  // 40
    op(1, 1, 0, 0),  // 41: ConstantTrue
    op(1, 1, 0, 0),  // 42: ConstantFalse
    op(1, 1, 0, 0),  // 43: Constant
    op(1, 1, 9, 0),  // 44: ConstantComposite
    op(1, 1, 0, 1),  // 45: ConstantSampler
    op(1, 1, 0, 0),  // 46: ConstantNull
    op(1, 1, 0, 0),  // 47
    op(1, 1, 0, 0),  // 48: SpecConstantTrue
    op(1, 1, 0, 0),  // 49: SpecConstantFalse
    op(1, 1, 0, 0),  // 50: SpecConstant
    op(1, 1, 9, 0),  // 51: SpecConstantComposite
    op(1, 1, 0, 0),  // 52: SpecConstantOp
    op(1, 1, 0, 0),  // 53
    op(1, 1, 0, 1),  // 54: Function
    op(1, 1, 0, 0),  // 55: FunctionParameter
    op(0, 0, 0, 0),  // 56: FunctionEnd
    op(1, 1, 9, 0),  // 57: FunctionCall
    op(1, 1, 0, 0),  // 58
    op(1, 1, 0, 1),  // 59: Variable
    op(1, 1, 0, 0),  // 60: ImageTexelPointer
    op(1, 1, 1, 1),  // 61: Load
    op(0, 0, 2, 1),  // 62: Store
    op(0, 0, 0, 0),  // 63: CopyMemory
    op(0, 0, 0, 0),  // 64: CopyMemorySized
    op(1, 1, 0, 1),  // 65: AccessChain
    op(1, 1, 0, 0),  // 66: InBoundsAccessChain
    op(1, 1, 0, 0),  // 67: PtrAccessChain
    op(1, 1, 0, 0),  // 68: ArrayLength
    op(1, 1, 0, 0),  // 69: GenericPtrMemSemantics
    op(1, 1, 0, 0),  // 70: InBoundsPtrAccessChain
    op(0, 0, 0, 1),  // 71: Decorate
    op(0, 0, 0, 1),  // 72: MemberDecorate
    op(1, 0, 0, 0),  // 73: DecorationGroup
    op(0, 0, 0, 0),  // 74: GroupDecorate
    op(0, 0, 0, 0),  // 75: GroupMemberDecorate
    op(1, 1, 0, 0),  // 76
    op(1, 1, 1, 1),  // 77: VectorExtractDynamic
    op(1, 1, 2, 1),  // 78: VectorInsertDynamic
    op(1, 1, 2, 1),  // 79: VectorShuffle
    op(1, 1, 9, 0),  // 80: CompositeConstruct
    op(1, 1, 1, 1),  // 81: CompositeExtract
    op(1, 1, 2, 1),  // 82: CompositeInsert
    op(1, 1, 1, 0),  // 83: CopyObject
    op(1, 1, 0, 0),  // 84: Transpose
    op(1, 1, 0, 0),  // 85
    op(1, 1, 0, 0),  // 86: SampledImage
    op(1, 1, 2, 1),  // 87: ImageSampleImplicitLod
    op(1, 1, 2, 1),  // 88: ImageSampleExplicitLod
    op(1, 1, 3, 1),  // 89: ImageSampleDrefImplicitLod
    op(1, 1, 3, 1),  // 90: ImageSampleDrefExplicitLod
    op(1, 1, 2, 1),  // 91: ImageSampleProjImplicitLod
    op(1, 1, 2, 1),  // 92: ImageSampleProjExplicitLod
    op(1, 1, 3, 1),  // 93: ImageSampleProjDrefImplicitLod
    op(1, 1, 3, 1),  // 94: ImageSampleProjDrefExplicitLod
    op(1, 1, 2, 1),  // 95: ImageFetch
    op(1, 1, 3, 1),  // 96: ImageGather
    op(1, 1, 3, 1),  // 97: ImageDrefGather
    op(1, 1, 2, 1),  // 98: ImageRead
    op(0, 0, 3, 1),  // 99: ImageWrite
    op(1, 1, 1, 0),  // 100: Image
    op(1, 1, 1, 0),  // 101: ImageQueryFormat
    op(1, 1, 1, 0),  // 102: ImageQueryOrder
    op(1, 1, 2, 0),  // 103: ImageQuerySizeLod
    op(1, 1, 1, 0),  // 104: ImageQuerySize
    op(1, 1, 2, 0),  // 105: ImageQueryLod
    op(1, 1, 1, 0),  // 106: ImageQueryLevels
    op(1, 1, 1, 0),  // 107: ImageQuerySamples
    op(1, 1, 0, 0),  // 108
    op(1, 1, 1, 0),  // 109: ConvertFToU
    op(1, 1, 1, 0),  // 110: ConvertFToS
    op(1, 1, 1, 0),  // 111: ConvertSToF
    op(1, 1, 1, 0),  // 112: ConvertUToF
    op(1, 1, 1, 0),  // 113: UConvert
    op(1, 1, 1, 0),  // 114: SConvert
    op(1, 1, 1, 0),  // 115: FConvert
    op(1, 1, 1, 0),  // 116: QuantizeToF16
    op(1, 1, 1, 0),  // 117: ConvertPtrToU
    op(1, 1, 1, 0),  // 118: SatConvertSToU
    op(1, 1, 1, 0),  // 119: SatConvertUToS
    op(1, 1, 1, 0),  // 120: ConvertUToPtr
    op(1, 1, 1, 0),  // 121: PtrCastToGeneric
    op(1, 1, 1, 0),  // 122: GenericCastToPtr
    op(1, 1, 1, 1),  // 123: GenericCastToPtrExplicit
    op(1, 1, 1, 0),  // 124: Bitcast
    op(1, 1, 0, 0),  // 125
    op(1, 1, 1, 0),  // 126: SNegate
    op(1, 1, 1, 0),  // 127: FNegate
    op(1, 1, 2, 0),  // 128: IAdd
    op(1, 1, 2, 0),  // 129: FAdd
    op(1, 1, 2, 0),  // 130: ISub
    op(1, 1, 2, 0),  // 131: FSub
    op(1, 1, 2, 0),  // 132: IMul
    op(1, 1, 2, 0),  // 133: FMul
    op(1, 1, 2, 0),  // 134: UDiv
    op(1, 1, 2, 0),  // 135: SDiv
    op(1, 1, 2, 0),  // 136: FDiv
    op(1, 1, 2, 0),  // 137: UMod
    op(1, 1, 2, 0),  // 138: SRem
    op(1, 1, 2, 0),  // 139: SMod
    op(1, 1, 2, 0),  // 140: FRem
    op(1, 1, 2, 0),  // 141: FMod
    op(1, 1, 2, 0),  // 142: VectorTimesScalar
    op(1, 1, 2, 0),  // 143: MatrixTimesScalar
    op(1, 1, 2, 0),  // 144: VectorTimesMatrix
    op(1, 1, 2, 0),  // 145: MatrixTimesVector
    op(1, 1, 2, 0),  // 146: MatrixTimesMatrix
    op(1, 1, 2, 0),  // 147: OuterProduct
    op(1, 1, 2, 0),  // 148: Dot
    op(1, 1, 2, 0),  // 149: IAddCarry
    op(1, 1, 2, 0),  // 150: ISubBorrow
    op(1, 1, 2, 0),  // 151: UMulExtended
    op(1, 1, 2, 0),  // 152: SMulExtended
    op(1, 1, 0, 0),  // 153
    op(1, 1, 1, 0),  // 154: Any
    op(1, 1, 1, 0),  // 155: All
    op(1, 1, 1, 0),  // 156: IsNan
    op(1, 1, 1, 0),  // 157: IsInf
    op(1, 1, 1, 0),  // 158: IsFinite
    op(1, 1, 1, 0),  // 159: IsNormal
    op(1, 1, 1, 0),  // 160: SignBitSet
    op(1, 1, 2, 0),  // 161: LessOrGreater
    op(1, 1, 2, 0),  // 162: Ordered
    op(1, 1, 2, 0),  // 163: Unordered
    op(1, 1, 2, 0),  // 164: LogicalEqual
    op(1, 1, 2, 0),  // 165: LogicalNotEqual
    op(1, 1, 2, 0),  // 166: LogicalOr
    op(1, 1, 2, 0),  // 167: LogicalAnd
    op(1, 1, 1, 0),  // 168: LogicalNot
    op(1, 1, 3, 0),  // 169: Select
    op(1, 1, 2, 0),  // 170: IEqual
    op(1, 1, 2, 0),  // 171: INotEqual
    op(1, 1, 2, 0),  // 172: UGreaterThan
    op(1, 1, 2, 0),  // 173: SGreaterThan
    op(1, 1, 2, 0),  // 174: UGreaterThanEqual
    op(1, 1, 2, 0),  // 175: SGreaterThanEqual
    op(1, 1, 2, 0),  // 176: ULessThan
    op(1, 1, 2, 0),  // 177: SLessThan
    op(1, 1, 2, 0),  // 178: ULessThanEqual
    op(1, 1, 2, 0),  // 179: SLessThanEqual
    op(1, 1, 2, 0),  // 180: FOrdEqual
    op(1, 1, 2, 0),  // 181: FUnordEqual
    op(1, 1, 2, 0),  // 182: FOrdNotEqual
    op(1, 1, 2, 0),  // 183: FUnordNotEqual
    op(1, 1, 2, 0),  // 184: FOrdLessThan
    op(1, 1, 2, 0),  // 185: FUnordLessThan
    op(1, 1, 2, 0),  // 186: FOrdGreaterThan
    op(1, 1, 2, 0),  // 187: FUnordGreaterThan
    op(1, 1, 2, 0),  // 188: FOrdLessThanEqual
    op(1, 1, 2, 0),  // 189: FUnordLessThanEqual
    op(1, 1, 2, 0),  // 190: FOrdGreaterThanEqual
    op(1, 1, 2, 0),  // 191: FUnordGreaterThanEqual
    op(1, 1, 0, 0),  // 192
    op(1, 1, 0, 0),  // 193
    op(1, 1, 2, 0),  // 194: ShiftRightLogical
    op(1, 1, 2, 0),  // 195: ShiftRightArithmetic
    op(1, 1, 2, 0),  // 196: ShiftLeftLogical
    op(1, 1, 2, 0),  // 197: BitwiseOr
    op(1, 1, 2, 0),  // 198: BitwiseXor
    op(1, 1, 2, 0),  // 199: BitwiseAnd
    op(1, 1, 1, 0),  // 200: Not
    op(1, 1, 4, 0),  // 201: BitFieldInsert
    op(1, 1, 3, 0),  // 202: BitFieldSExtract
    op(1, 1, 3, 0),  // 203: BitFieldUExtract
    op(1, 1, 1, 0),  // 204: BitReverse
    op(1, 1, 1, 0),  // 205: BitCount
    op(1, 1, 0, 0),  // 206
    op(1, 1, 0, 0),  // 207: DPdx
    op(1, 1, 0, 0),  // 208: DPdy
    op(1, 1, 0, 0),  // 209: Fwidth
    op(1, 1, 0, 0),  // 210: DPdxFine
    op(1, 1, 0, 0),  // 211: DPdyFine
    op(1, 1, 0, 0),  // 212: FwidthFine
    op(1, 1, 0, 0),  // 213: DPdxCoarse
    op(1, 1, 0, 0),  // 214: DPdyCoarse
    op(1, 1, 0, 0),  // 215: FwidthCoarse
    op(1, 1, 0, 0),  // 216
    op(1, 1, 0, 0),  // 217
    op(0, 0, 0, 0),  // 218: EmitVertex
    op(0, 0, 0, 0),  // 219: EndPrimitive
    op(0, 0, 0, 0),  // 220: EmitStreamVertex
    op(0, 0, 0, 0),  // 221: EndStreamPrimitive
    op(1, 1, 0, 0),  // 222
    op(1, 1, 0, 0),  // 223
    op(0, 0, -3, 0), // 224: ControlBarrier
    op(0, 0, -2, 0), // 225: MemoryBarrier
    op(1, 1, 0, 0),  // 226
    op(1, 1, 0, 0),  // 227: AtomicLoad
    op(0, 0, 0, 0),  // 228: AtomicStore
    op(1, 1, 0, 0),  // 229: AtomicExchange
    op(1, 1, 0, 0),  // 230: AtomicCompareExchange
    op(1, 1, 0, 0),  // 231: AtomicCompareExchangeWeak
    op(1, 1, 0, 0),  // 232: AtomicIIncrement
    op(1, 1, 0, 0),  // 233: AtomicIDecrement
    op(1, 1, 0, 0),  // 234: AtomicIAdd
    op(1, 1, 0, 0),  // 235: AtomicISub
    op(1, 1, 0, 0),  // 236: AtomicSMin
    op(1, 1, 0, 0),  // 237: AtomicUMin
    op(1, 1, 0, 0),  // 238: AtomicSMax
    op(1, 1, 0, 0),  // 239: AtomicUMax
    op(1, 1, 0, 0),  // 240: AtomicAnd
    op(1, 1, 0, 0),  // 241: AtomicOr
    op(1, 1, 0, 0),  // 242: AtomicXor
    op(1, 1, 0, 0),  // 243
    op(1, 1, 0, 0),  // 244
    op(1, 1, 0, 0),  // 245: Phi
    op(0, 0, -2, 1), // 246: LoopMerge
    op(0, 0, -1, 1), // 247: SelectionMerge
    op(1, 0, 0, 0),  // 248: Label
    op(0, 0, -1, 0), // 249: Branch
    op(0, 0, -3, 1), // 250: BranchConditional
    op(0, 0, 0, 0),  // 251: Switch
    op(0, 0, 0, 0),  // 252: Kill
    op(0, 0, 0, 0),  // 253: Return
    op(0, 0, 0, 0),  // 254: ReturnValue
    op(0, 0, 0, 0),  // 255: Unreachable
    op(0, 0, 0, 0),  // 256: LifetimeStart
    op(0, 0, 0, 0),  // 257: LifetimeStop
    op(1, 1, 0, 0),  // 258
    op(1, 1, 0, 0),  // 259: GroupAsyncCopy
    op(0, 0, 0, 0),  // 260: GroupWaitEvents
    op(1, 1, 0, 0),  // 261: GroupAll
    op(1, 1, 0, 0),  // 262: GroupAny
    op(1, 1, 0, 0),  // 263: GroupBroadcast
    op(1, 1, 0, 0),  // 264: GroupIAdd
    op(1, 1, 0, 0),  // 265: GroupFAdd
    op(1, 1, 0, 0),  // 266: GroupFMin
    op(1, 1, 0, 0),  // 267: GroupUMin
    op(1, 1, 0, 0),  // 268: GroupSMin
    op(1, 1, 0, 0),  // 269: GroupFMax
    op(1, 1, 0, 0),  // 270: GroupUMax
    op(1, 1, 0, 0),  // 271: GroupSMax
    op(1, 1, 0, 0),  // 272
    op(1, 1, 0, 0),  // 273
    op(1, 1, 0, 0),  // 274: ReadPipe
    op(1, 1, 0, 0),  // 275: WritePipe
    op(1, 1, 0, 0),  // 276: ReservedReadPipe
    op(1, 1, 0, 0),  // 277: ReservedWritePipe
    op(1, 1, 0, 0),  // 278: ReserveReadPipePackets
    op(1, 1, 0, 0),  // 279: ReserveWritePipePackets
    op(0, 0, 0, 0),  // 280: CommitReadPipe
    op(0, 0, 0, 0),  // 281: CommitWritePipe
    op(1, 1, 0, 0),  // 282: IsValidReserveId
    op(1, 1, 0, 0),  // 283: GetNumPipePackets
    op(1, 1, 0, 0),  // 284: GetMaxPipePackets
    op(1, 1, 0, 0),  // 285: GroupReserveReadPipePackets
    op(1, 1, 0, 0),  // 286: GroupReserveWritePipePackets
    op(0, 0, 0, 0),  // 287: GroupCommitReadPipe
    op(0, 0, 0, 0),  // 288: GroupCommitWritePipe
    op(1, 1, 0, 0),  // 289
    op(1, 1, 0, 0),  // 290
    op(1, 1, 0, 0),  // 291: EnqueueMarker
    op(1, 1, 0, 0),  // 292: EnqueueKernel
    op(1, 1, 0, 0),  // 293: GetKernelNDrangeSubGroupCount
    op(1, 1, 0, 0),  // 294: GetKernelNDrangeMaxSubGroupSize
    op(1, 1, 0, 0),  // 295: GetKernelWorkGroupSize
    op(1, 1, 0, 0),  // 296: GetKernelPreferredWorkGroupSizeMultiple
    op(0, 0, 0, 0),  // 297: RetainEvent
    op(0, 0, 0, 0),  // 298: ReleaseEvent
    op(1, 1, 0, 0),  // 299: CreateUserEvent
    op(1, 1, 0, 0),  // 300: IsValidEvent
    op(0, 0, 0, 0),  // 301: SetUserEventStatus
    op(0, 0, 0, 0),  // 302: CaptureEventProfilingInfo
    op(1, 1, 0, 0),  // 303: GetDefaultQueue
    op(1, 1, 0, 0),  // 304: BuildNDRange
    op(1, 1, 2, 1),  // 305: ImageSparseSampleImplicitLod
    op(1, 1, 2, 1),  // 306: ImageSparseSampleExplicitLod
    op(1, 1, 3, 1),  // 307: ImageSparseSampleDrefImplicitLod
    op(1, 1, 3, 1),  // 308: ImageSparseSampleDrefExplicitLod
    op(1, 1, 2, 1),  // 309: ImageSparseSampleProjImplicitLod
    op(1, 1, 2, 1),  // 310: ImageSparseSampleProjExplicitLod
    op(1, 1, 3, 1),  // 311: ImageSparseSampleProjDrefImplicitLod
    op(1, 1, 3, 1),  // 312: ImageSparseSampleProjDrefExplicitLod
    op(1, 1, 2, 1),  // 313: ImageSparseFetch
    op(1, 1, 3, 1),  // 314: ImageSparseGather
    op(1, 1, 3, 1),  // 315: ImageSparseDrefGather
    op(1, 1, 1, 0),  // 316: ImageSparseTexelsResident
    op(0, 0, 0, 0),  // 317: NoLine
    op(1, 1, 0, 0),  // 318: AtomicFlagTestAndSet
    op(0, 0, 0, 0),  // 319: AtomicFlagClear
    op(1, 1, 0, 0),  // 320: ImageSparseRead
    op(1, 1, 0, 0),  // 321: SizeOf
    op(1, 1, 0, 0),  // 322: TypePipeStorage
    op(1, 1, 0, 0),  // 323: ConstantPipeStorage
    op(1, 1, 0, 0),  // 324: CreatePipeFromPipeStorage
    op(1, 1, 0, 0),  // 325: GetKernelLocalSizeForSubgroupCount
    op(1, 1, 0, 0),  // 326: GetKernelMaxNumSubgroups
    op(1, 1, 0, 0),  // 327: TypeNamedBarrier
    op(1, 1, 0, 1),  // 328: NamedBarrierInitialize
    op(0, 0, -2, 1), // 329: MemoryNamedBarrier
    op(1, 1, 0, 0),  // 330: ModuleProcessed
];

fn op_info(code: u32) -> OpData {
    SPIRV_OP_DATA
        .get(code as usize)
        .copied()
        .unwrap_or(op(0, 0, 0, 0))
}

fn remap_op(code: u32) -> u32 {
    match code {
        OP_DECORATE => OP_NOP,
        OP_NOP => OP_DECORATE,
        OP_LOAD => OP_UNDEF,
        OP_UNDEF => OP_LOAD,
        OP_STORE => OP_SOURCE_CONTINUED,
        OP_SOURCE_CONTINUED => OP_STORE,
        OP_ACCESS_CHAIN => OP_SOURCE,
        OP_SOURCE => OP_ACCESS_CHAIN,
        OP_VECTOR_SHUFFLE => OP_SOURCE_EXTENSION,
        OP_SOURCE_EXTENSION => OP_VECTOR_SHUFFLE,
        OP_MEMBER_DECORATE => OP_STRING,
        OP_STRING => OP_MEMBER_DECORATE,
        OP_LABEL => OP_LINE,
        OP_LINE => OP_LABEL,
        OP_VARIABLE => 9,
        9 => OP_VARIABLE,
        OP_FMUL => OP_EXTENSION,
        OP_EXTENSION => OP_FMUL,
        OP_FADD => OP_EXT_INST_IMPORT,
        OP_EXT_INST_IMPORT => OP_FADD,
        OP_TYPE_POINTER => OP_MEMORY_MODEL,
        OP_MEMORY_MODEL => OP_TYPE_POINTER,
        OP_FNEGATE => OP_ENTRY_POINT,
        OP_ENTRY_POINT => OP_FNEGATE,
        other => other,
    }
}

fn decode_len(code: u32, mut len: u32) -> u32 {
    len += 1;
    match code {
        OP_VECTOR_SHUFFLE | OP_VECTOR_SHUFFLE_COMPACT => len += 4,
        OP_DECORATE => len += 2,
        OP_LOAD | OP_ACCESS_CHAIN => len += 3,
        _ => {}
    }
    len
}

fn zig_decode(u: u32) -> i32 {
    if (u & 1) != 0 {
        !(u >> 1) as i32
    } else {
        (u >> 1) as i32
    }
}

fn read_varint(data: &[u8], pos: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    let mut shift = 0u32;
    while *pos < data.len() {
        let b = data[*pos];
        *pos += 1;
        v |= ((b & 0x7F) as u32).wrapping_shl(shift);
        shift += 7;
        if (b & 0x80) == 0 {
            return Some(v);
        }
        if shift >= 35 {
            return None;
        }
    }
    None
}

/// Decodes a SMOL-V buffer into a standard SPIR-V `Vec<u32>` word stream.
pub fn decode_smolv(data: &[u8]) -> Option<Vec<u32>> {
    if data.len() < HEADER_SIZE {
        return None;
    }
    let magic = u32::from_le_bytes(data[0..4].try_into().ok()?);
    if magic != SMOL_HEADER_MAGIC {
        return None;
    }
    let spv_version = u32::from_le_bytes(data[4..8].try_into().ok()?);
    let generator = u32::from_le_bytes(data[8..12].try_into().ok()?);
    let bound = u32::from_le_bytes(data[12..16].try_into().ok()?);
    let schema = u32::from_le_bytes(data[16..20].try_into().ok()?);
    let decoded_size = u32::from_le_bytes(data[20..24].try_into().ok()?) as usize;
    if decoded_size < 20 || decoded_size % 4 != 0 || decoded_size > 64 * 1024 * 1024 {
        return None;
    }

    let expected_words = decoded_size / 4;
    let mut out = Vec::with_capacity(expected_words);
    out.push(SPIRV_HEADER_MAGIC);
    out.push(spv_version);
    out.push(generator);
    out.push(bound);
    out.push(schema);

    let mut pos = HEADER_SIZE;
    let mut prev_result: i32 = 0;
    let mut prev_decorate: i32 = 0;

    while pos < data.len() {
        let val = read_varint(data, &mut pos)?;
        let raw_len = ((val >> 20) << 4) | ((val >> 4) & 0xF);
        let raw_op = ((val >> 4) & 0xFFF0) | (val & 0xF);
        let mut op_code = remap_op(raw_op);
        let instr_len = decode_len(op_code, raw_len);

        let was_swizzle = op_code == OP_VECTOR_SHUFFLE_COMPACT;
        if was_swizzle {
            op_code = OP_VECTOR_SHUFFLE;
        }
        out.push((instr_len << 16) | op_code);

        let info = op_info(op_code);
        let mut ioffs = 1u32;

        if info.has_type != 0 {
            let v = read_varint(data, &mut pos)?;
            out.push(v);
            ioffs += 1;
        }

        if info.has_result != 0 {
            let v = read_varint(data, &mut pos)?;
            let zds = prev_result.wrapping_add(zig_decode(v));
            out.push(zds as u32);
            prev_result = zds;
            ioffs += 1;
        }

        if op_code == OP_DECORATE || op_code == OP_MEMBER_DECORATE {
            let v = read_varint(data, &mut pos)?;
            let zds = prev_decorate.wrapping_add(v as i32);
            out.push(zds as u32);
            prev_decorate = zds;
            ioffs += 1;
        }

        let mut relative_count = info.delta_from_result as i32;
        let inverted = relative_count < 0;
        if inverted {
            relative_count = -relative_count;
        }
        for _ in 0..relative_count {
            if ioffs >= instr_len {
                break;
            }
            let v = read_varint(data, &mut pos)?;
            let zd = if inverted { zig_decode(v) } else { v as i32 };
            out.push(prev_result.wrapping_sub(zd) as u32);
            ioffs += 1;
        }

        if was_swizzle && instr_len <= 9 {
            if pos >= data.len() {
                return None;
            }
            let swizzle = data[pos] as u32;
            pos += 1;
            if instr_len > 5 {
                out.push(swizzle >> 6);
            }
            if instr_len > 6 {
                out.push((swizzle >> 4) & 3);
            }
            if instr_len > 7 {
                out.push((swizzle >> 2) & 3);
            }
            if instr_len > 8 {
                out.push(swizzle & 3);
            }
        } else if info.varrest != 0 {
            while ioffs < instr_len {
                let v = read_varint(data, &mut pos)?;
                out.push(v);
                ioffs += 1;
            }
        } else {
            while ioffs < instr_len {
                if pos + 4 > data.len() {
                    return None;
                }
                let w = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?);
                pos += 4;
                out.push(w);
                ioffs += 1;
            }
        }
    }

    if out.len() != expected_words {
        return None;
    }
    Some(out)
}
