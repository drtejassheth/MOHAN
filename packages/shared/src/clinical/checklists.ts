// Documented checklists (each item is recorded with time + author) and reference cards.
// Wording is paraphrased from the cited sources; page references in registry.ts.

export interface ChecklistDef { code: string; version: string; title: string; ownerCode: string; sections: { id: string; title: string; items: { id: string; text: string }[] }[] }

export const CHECKLISTS: ChecklistDef[] = [
  {
    code: 'checklist.abcde-ed', version: '1.0.0', title: 'ABCDE approach (Emergency STP)', ownerCode: 'Med1a',
    sections: [
      { id: 'a', title: 'A — Airway', items: [
        { id: 'a_talk', text: 'Can the patient talk? Look/listen/feel for obstruction, noisy breathing, hoarseness' },
        { id: 'a_cspine', text: 'C-spine protected if trauma not excluded' },
        { id: 'a_manage', text: 'Airway cleared; basic/advanced airway as needed' },
      ] },
      { id: 'b', title: 'B — Breathing', items: [
        { id: 'b_assess', text: 'RR, chest movement, tracheal position, air entry, percussion, SpO₂' },
        { id: 'b_o2', text: 'Oxygen started per oxygen guide (RR >20 or SpO₂ <94%)' },
        { id: 'b_ptx', text: 'Tension/open pneumothorax excluded or decompressed' },
      ] },
      { id: 'c', title: 'C — Circulation', items: [
        { id: 'c_shock', text: 'Signs of shock assessed (pulse, BP, capillary refill, peripheries)' },
        { id: 'c_bleed', text: 'Bleeding controlled' },
        { id: 'c_iv', text: 'Two large-bore IV cannulas; bloods incl. crossmatch sent' },
        { id: 'c_uo', text: 'IV fluids started as indicated; urine output monitored' },
      ] },
      { id: 'd', title: 'D — Disability', items: [
        { id: 'd_avpu', text: 'AVPU / GCS and pupils recorded' },
        { id: 'd_glucose', text: 'Blood glucose checked' },
      ] },
      { id: 'e', title: 'E — Exposure', items: [
        { id: 'e_expose', text: 'Fully exposed with privacy; temperature controlled' },
      ] },
    ],
  },
  {
    code: 'checklist.xabcde-trauma', version: '1.0.0', title: 'Trauma primary survey — xABCDE (STG / ATLS 11)', ownerCode: 'Med1b',
    sections: [
      { id: 'x', title: 'x — Exsanguinating haemorrhage', items: [
        { id: 'x_pressure', text: 'Direct pressure / pressure dressing applied' },
        { id: 'x_tourniquet', text: 'Tourniquet or haemostatic dressing for rapid extremity bleeding (time recorded)' },
        { id: 'x_mhp', text: 'Massive haemorrhage protocol considered for class III/IV shock' },
      ] },
      { id: 'a', title: 'A — Airway with C-spine motion restriction', items: [
        { id: 'a_verbal', text: 'Verbal response checked; suction; jaw thrust with inline stabilisation' },
        { id: 'a_collar', text: 'Semirigid collar / spinal motion restriction' },
        { id: 'a_definitive', text: 'Definitive airway if airway integrity doubtful or GCS ≤8–10 (LEMON assessed)' },
      ] },
      { id: 'b', title: 'B — Breathing', items: [
        { id: 'b_expose', text: 'Neck and chest exposed; JVD, trachea, chest excursion, air entry, SpO₂' },
        { id: 'b_tension', text: 'Tension pneumothorax decompressed then chest tube' },
        { id: 'b_o2', text: 'Oxygen; EtCO₂ monitored when ventilated' },
      ] },
      { id: 'c', title: 'C — Circulation & haemorrhage control', items: [
        { id: 'c_iv', text: 'Two 16G IV cannulas; type & crossmatch, ABG, UPT (females 15–49)' },
        { id: 'c_fluid', text: 'Warmed RL 1 L adult (20 mL/kg if <40 kg) then blood for class III/IV' },
        { id: 'c_txa', text: 'Tranexamic acid 1 g within 3 h of injury + 1 g over 8 h (severely injured)' },
        { id: 'c_source', text: 'Source search: chest, abdomen, pelvis, long bones, external (E-FAST, CXR, pelvic XR)' },
        { id: 'c_binder', text: 'Pelvic binder if pelvic fracture suspected (before intubation)' },
      ] },
      { id: 'd', title: 'D — Disability', items: [
        { id: 'd_gcs', text: 'GCS, pupils, lateralising signs, cord level' },
        { id: 'd_glucose', text: 'Glucose checked; repeat neuro exam after perfusion restored' },
      ] },
      { id: 'e', title: 'E — Exposure', items: [
        { id: 'e_expose', text: 'Fully exposed; log roll with spinal precautions' },
        { id: 'e_warm', text: 'Hypothermia prevented (warmer, blankets, warmed fluids)' },
      ] },
    ],
  },
  {
    code: 'checklist.trauma-transfer', version: '1.0.0', title: 'Transfer readiness (Trauma STG ch. 15)', ownerCode: 'Med1b',
    sections: [{ id: 't', title: 'Before transfer', items: [
      { id: 't_airway', text: 'Airway secured if required; suction; gastric tube if distension' },
      { id: 't_breathing', text: 'Oxygen / ventilation; chest tube if needed' },
      { id: 't_bleeding', text: 'External bleeding controlled; tourniquet time recorded' },
      { id: 't_access', text: 'Two large-bore IV lines; fluids/blood continuing' },
      { id: 't_urine', text: 'Urinary catheter (unless contraindicated); output monitored' },
      { id: 't_spine', text: 'Spinal motion restriction maintained' },
      { id: 't_pregnancy', text: 'Pregnancy >20 weeks: left tilt; receiving unit can manage mother and baby' },
      { id: 't_handover', text: 'Receiving facility contacted; documents, imaging, labs, MLC details handed over' },
    ] }],
  },
  {
    code: 'checklist.burn-primary', version: '1.0.0', title: 'Burn primary survey & first aid (Burns STG)', ownerCode: 'Med1c',
    sections: [{ id: 'p', title: 'Primary survey', items: [
      { id: 'p_airway', text: 'Airway assessed for inhalation injury (soot, hoarseness, stridor, facial burns); C-spine considered' },
      { id: 'p_o2', text: 'Humidified high-flow oxygen; SpO₂ monitored' },
      { id: 'p_iv', text: 'Two wide-bore IV cannulas through unburnt skin' },
      { id: 'p_neuro', text: 'Consciousness, pupils, glucose' },
      { id: 'p_expose', text: 'Clothing and jewellery removed; hypothermia prevented' },
      { id: 'p_weight', text: 'Weight measured/estimated before dressing' },
      { id: 'p_tt', text: 'Tetanus toxoid 0.5 mL IM if not already given' },
      { id: 'p_analgesia', text: 'Analgesia before wound cleaning' },
    ] }],
  },
];

export function findChecklist(code: string) { return CHECKLISTS.find(c => c.code === code); }
export function checklistItemIds(code: string): Set<string> {
  return new Set(findChecklist(code)?.sections.flatMap(s => s.items.map(i => i.id)) ?? []);
}

/** Trauma injury pathways — reference cards (STG Trauma chapters 5–10). */
export const INJURY_PATHWAYS = [
  { id: 'thoracic', title: 'Thoracic trauma', chapter: 'Ch. 5', points: [
    'Tension pneumothorax: needle decompression then chest tube.',
    'Open pneumothorax: occlusive dressing taped on three sides, then chest tube.',
    'Massive haemothorax: chest tube; operative decision on physiology (ATLS 11 removed strict volume criteria).',
    'Use POCUS/E-FAST and bedside CXR; involve anaesthesia early for difficult airway.',
  ] },
  { id: 'abdomen_pelvis', title: 'Abdominal & pelvic trauma', chapter: 'Ch. 6', points: [
    'Identify and stop bleeding during C; pelvic compression test once, carefully.',
    'Pelvic binder centred over greater trochanters, limbs internally rotated — before intubation.',
    'Activate massive transfusion early in haemorrhagic shock; non/transient responders to OT or IR.',
    'Look for seat-belt sign, Cullen/Grey-Turner, blood at meatus (no catheter — urethrogram).',
  ] },
  { id: 'head', title: 'Head trauma', chapter: 'Ch. 7', points: [
    'GCS: mild 13–15, moderate 9–12, severe 3–8. Isolated TBI rarely causes hypotension — search for bleeding.',
    'Severe TBI: intubate; SpO₂ >98%, PaO₂ >100, PaCO₂ ~35 (avoid hyperventilation), SBP >100–110.',
    'Mild TBI CT indications include age >65, vomiting >2, LOC >5 min, amnesia >30 min, dangerous mechanism, anticoagulants.',
    'No steroids for raised ICP; hypertonic saline or mannitol per neurosurgery.',
  ] },
  { id: 'maxfac', title: 'Oral & maxillofacial trauma', chapter: 'Ch. 8', points: [
    'Airway first: displaced maxilla, clots, teeth, dentures, tongue fall-back.',
    'Control bleeding: pressure, anterior/posterior nasal packing, reposition bone segments.',
    'Assume cervical spine injury with head/face trauma until cleared.',
  ] },
  { id: 'spine', title: 'Spine trauma', chapter: 'Ch. 9', points: [
    'Collar and spinal motion restriction; avoid spine board >2 h; log roll for secondary survey.',
    'NEXUS / Canadian C-spine rule when appropriate; CT preferred imaging.',
    'Document level and ASIA impairment scale (ATLS 11).',
  ] },
  { id: 'msk', title: 'Musculoskeletal trauma', chapter: 'Ch. 10', points: [
    'Stepwise bleeding control: pressure → dressing → proximal pressure → tourniquet → realign/splint.',
    'Bilateral femur fractures can cause major blood loss; splint long bones.',
    'Crush syndrome: aggressive normal saline, urine output target 200–300 mL/h per STG.',
  ] },
] as const;

export const MLC_TRIGGERS = ['Road traffic injury', 'Assault / violence', 'Burns (any)', 'Poisoning', 'Fall from height', 'Industrial / occupational injury', 'Firearm / explosive', 'Unknown / brought dead', 'Sexual assault'] as const;
