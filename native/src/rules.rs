use crate::application::{
    Cue, Preferences,
    local_rules_engine::{apply_local_rules,validate_local_rule,ApplyOptions},
    local_rules_schema::{
        LocalRule, MAX_FILTER_RULES, SubtitleFilterConfig, normalize_fuzzy_key,
        sanitize_subtitle_filter_config,
    },
};
use std::sync::LazyLock;

#[derive(serde::Deserialize)]
pub struct Catalog {
    pub defaults: Vec<LocalRule>,
    pub presets: Vec<Preset>
}
#[derive(serde::Deserialize)]
pub struct Preset {
    pub id: String,
    pub label: String,
    pub description: String,
    rules: Vec<String>,
}
pub static CATALOG:LazyLock<Catalog>=LazyLock::new(||serde_json::from_str(include_str!(concat!(env!("OUT_DIR"),"/rules.json"))).expect("内置规则目录"));

pub fn upgrade(p:&mut Preferences) {
    if p.substitutions.trim().is_empty() {
        p.substitutions.clear();
    }
    if p.rule_table.is_empty() {
        let Ok(mut previous)=p.text_rules() else{return};
        // 已有替换表按保存的先后顺序执行，未选择过的内置处理不能改变已有听写结果。
        let keep=p.rules || p.media_rules || !previous.is_empty();
        p.rule_table=CATALOG.defaults.clone();
        if keep { for r in &mut p.rule_table {r.enabled=false} }
        p.rule_table.append(&mut previous);
        p.substitutions.clear();
        return;
    }
    if !p.substitutions.is_empty() {
        let Ok(mut previous)=p.text_rules() else{return};
        p.rule_table.append(&mut previous);
        p.substitutions.clear();
    }
    // 已升级配置缺失新增内置规则时，按预置表前驱位置补回，不改动用户已保存规则与开关。
    let known:std::collections::HashSet<String>=p.rule_table.iter().map(|r|r.id.clone()).collect();
    for (index,preset) in CATALOG.defaults.iter().enumerate() {
        if known.contains(&preset.id) { continue }
        let earlier:std::collections::HashSet<&str>=CATALOG.defaults[..index].iter().map(|r|r.id.as_str()).collect();
        let mut at=0;
        for (i,rule) in p.rule_table.iter().enumerate() {
            if earlier.contains(rule.id.as_str()) { at=i+1 }
        }
        p.rule_table.insert(at, preset.clone());
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub fn custom(r:&LocalRule)->bool{
    r.is_find_mode() && r.enabled && !r.find.trim().is_empty()
}
#[cfg(any(windows, target_os = "macos"))]
pub fn run(text:&str,rules:&[LocalRule])->Result<String,String>{
    apply_local_rules(text,rules,&ApplyOptions::dictation())
}
#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone,Copy)]
pub enum Adjustment {
    Enabled,
    Preset(&'static Preset),
    Typography
}

#[cfg(any(windows, target_os = "macos"))]
fn preset_rules(p:&Preferences, preset:&Preset)->Result<Vec<LocalRule>,String>{
    if preset.id=="custom-find"{
        if !p.substitutions.trim().is_empty() {
            return Ok(p.text_rules()?.into_iter().filter(custom).collect())
        }
        return Ok(p.rule_table.iter().filter(|r|custom(r)).cloned().collect())
    }
    Ok(preset.rules.iter().filter_map(|id|{
        let mut rule=p.rule_table.iter().chain(&CATALOG.defaults).find(|r|&r.id==id)?.clone();
        rule.enabled=true;
        Some(rule)
    }).collect())
}

#[cfg(any(windows, target_os = "macos"))]
pub fn adjust(track:&mut Vec<Cue>,p:&Preferences,action:Adjustment)->Result<String,String>{
    if track.is_empty(){return Err("当前没有可优化的字幕".into())}
    let fmt=matches!(action,Adjustment::Typography).then(||p.typography());
    let selected;
    let (label,rules)=match action{
        Adjustment::Enabled=>{
            if !p.substitutions.trim().is_empty() {
                selected=p.text_rules()?;
                ("本地优化",&selected)
            }else{
                ("本地优化",&p.rule_table)
            }
        }
        Adjustment::Typography=>("智能排版",&p.rule_table),
        Adjustment::Preset(preset)=>{
            selected=preset_rules(p,preset)?;
            (preset.label.as_str(),&selected)
        }
    };
    if fmt.is_none() && !rules.iter().any(|r|r.enabled){return Err("当前没有已启用的本地规则，可在「管理本地规则」中开启".into())}
    let mut changed=0;
    let mut removals=vec![];
    for (index,cue) in track.iter_mut().enumerate(){
        if cue.text.trim().is_empty(){continue}
        let next=match &fmt {
            Some(f)=>cue.text.split('\u{2028}').map(|s| f.format(s)).collect::<Vec<_>>().join("\u{2028}"),
            None=>run(&cue.text,rules)?.trim().to_owned(),
        };
        if next.contains(['\r','\n']){return Err("规则产生多行文本，无法保留时间轴".into())}
        if next!=cue.text{
            if next.is_empty(){removals.push(index)}
            changed+=1;
            cue.text=next;
        }
    }
    if changed==0{return Ok(format!("{label}：未发现需要清理的内容"))}
    let removed=removals.len();
    if removed>0{
        let mut iter=removals.into_iter().peekable();
        let mut i=0;
        track.retain(|_|{let keep=iter.next_if_eq(&i).is_none();i+=1;keep});
    }
    let detail=if removed==0{String::new()}else{format!("（移除 {removed} 条空句）")};
    let key=if cfg!(target_os="macos"){"⌘Z"}else{"Ctrl+Z"};
    Ok(format!("{label}完成：调整 {changed} 条{detail}（{key} 可撤销）"))
}

#[cfg(any(windows, target_os = "macos"))]
pub fn terms(value:&str)->Vec<String>{
    let mut seen=std::collections::HashSet::new();
    value.split([',','，','、','|']).map(str::trim).filter(|s|!s.is_empty()&&seen.insert(s.to_lowercase())).map(str::to_owned).collect()
}
#[cfg(any(windows, target_os = "macos"))]
pub fn new_rule(find:bool)->LocalRule {
    LocalRule {
        id:uuid::Uuid::new_v4().to_string(),
        mode:if find{"find"}else{"regex"}.into(),
        flags:if find{"gi"}else{"g"}.into(),
        name:if find{""}else{"自定义规则"}.into(),
        ..Default::default()
    }
}
fn default_regex_name(pattern:&str)->String{
    let mut chars=pattern.chars();
    let head:String=chars.by_ref().take(24).collect();
    if chars.next().is_some(){format!("{head}…")}else{head}
}
fn split_blacklist(raw:&str)->(&str, Vec<String>){
    let trimmed=raw.trim();
    // 优先识别 `替换词 ! 黑名单`（要求 `!`/`！` 前后均有空白，避免误切 `!=`、`!important` 或单个感叹号替换词）。
    let mut prev_space=false;
    for (idx,ch) in trimmed.char_indices() {
        if prev_space && matches!(ch,'!'|'！') {
            let after=&trimmed[idx+ch.len_utf8()..];
            if let Some(rest)=after.strip_prefix(char::is_whitespace) {
                let bl=terms(rest);
                if !bl.is_empty() {
                    return (trimmed[..idx].trim_end(), bl);
                }
            }
        }
        prev_space=ch.is_whitespace();
    }
    // 其次识别空替换词加黑名单：`foo =  ! 黑名单` / `foo = ! 黑名单`。
    if let Some(rest)=trimmed.strip_prefix(['!','！']).and_then(|s|s.strip_prefix(char::is_whitespace)) {
        let bl=terms(rest);
        if !bl.is_empty() {
            return ("", bl);
        }
    }
    (trimmed, Vec::new())
}
fn split_find_line(line:&str)->Option<(&str,&str)>{
    ["=>","->","→","=","\t"].into_iter().filter_map(|sep|line.split_once(sep)).min_by_key(|(k,_)|k.len())
}
fn strip_case_prefix(line:&str)->(bool,&str){
    if let Some(body)=line.strip_prefix("[Aa]").filter(|rest|rest.is_empty()||rest.starts_with(char::is_whitespace)) {
        (true, body.trim_start())
    }else{
        (false, line)
    }
}
fn parse_regex_literal(left:&str)->Option<(&str,&str)>{
    left.strip_prefix('/')
        .and_then(|s|s.rsplit_once('/'))
        .filter(|(pat,flags)|!pat.is_empty() && flags.chars().all(|c|c.is_ascii_alphabetic()))
}
fn split_regex_line(line:&str)->Option<(&str,&str)>{
    if line.starts_with('/') {
        for (pos,_) in line.match_indices("=>") {
            let lhs=line[..pos].trim_end();
            if parse_regex_literal(lhs).is_some() {
                return Some((lhs, &line[pos+2..]));
            }
        }
    }
    line.split_once("=>").filter(|(l,_)|!l.trim().is_empty())
}
fn is_decorative_prefix(s:&str)->bool{
    let t=s.trim();
    t.is_empty() || t.chars().all(|c|matches!(c,'-'|'='|'*'|'#'|'~'|'_'|'>'|'<'))
}
fn parse_line(raw_line:&str,line_no:usize,find:bool,allow_bare:bool)->Result<Option<LocalRule>,String>{
    let line=raw_line.trim();
    if line.is_empty() || line.starts_with("//"){return Ok(None)}
    let mut r=new_rule(find);
    let line=if let Some(body)=line.strip_prefix('#'){
        let body=body.trim_start();
        let is_disabled_rule=if find {
            let (_,rest)=strip_case_prefix(body);
            split_find_line(rest).is_some_and(|(l,_)|!is_decorative_prefix(l) && !terms(l).is_empty())
        }else{
            split_regex_line(body).is_some_and(|(l,_)|!is_decorative_prefix(l))
        };
        if !is_disabled_rule { return Ok(None) }
        r.enabled=false;
        body
    }else{line};
    let invalid=||format!("第 {} 行格式错误", line_no);
    if find {
        let (sensitive,rest)=strip_case_prefix(line);
        if sensitive { r.flags="g".into(); }
        let (left,value,blacklist)=if let Some((l,right))=split_find_line(rest) {
            let (v,bl)=split_blacklist(right);
            (l,v,bl)
        }else if allow_bare {
            let (main,bl)=split_blacklist(rest);
            (main,"",bl)
        }else{
            return Err(invalid());
        };
        let mut keys=terms(left).into_iter();
        r.find=keys.next().ok_or_else(invalid)?;
        if allow_bare && normalize_fuzzy_key(&r.find).is_empty() {
            return Err(format!("第 {} 行：查找词至少需要包含一个有效文字或字母数字", line_no));
        }
        r.aliases=keys.collect();
        r.replacement=value.into();
        r.blacklist=blacklist;
    }else{
        let (left,right)=split_regex_line(line).ok_or_else(invalid)?;
        let left=left.trim();
        r.pattern=if let Some((pattern,flags))=parse_regex_literal(left){
            r.flags=flags.into();
            pattern.into()
        }else{left.into()};
        if r.pattern.is_empty(){return Err(invalid())}
        r.name=default_regex_name(&r.pattern);
        let (value,blacklist)=split_blacklist(right);
        r.replacement=value.into();
        r.blacklist=blacklist;
    }
    validate_local_rule(&r).map_err(|e|format!("第 {} 行：{e}",line_no))?;
    Ok(Some(r))
}
pub fn serialize(table:&[LocalRule],find:bool)->String{
    table.iter().filter(|r|!r.builtin && r.is_find_mode()==find).filter_map(|r|{
        let prefix=if r.enabled{""}else{"# "};
        let pattern=if find{
            let keys:Vec<&str>=std::iter::once(r.find.as_str()).chain(r.aliases.iter().map(String::as_str))
                .map(str::trim).filter(|s|!s.is_empty()).collect();
            if keys.is_empty(){return None}
            let case=if r.flags.contains('i'){""}else{"[Aa] "};
            format!("{case}{} =",keys.join(", "))
        }else{
            if r.pattern.is_empty(){return None}
            format!("/{}/{} =>",r.pattern,r.flags)
        };
        let bl:Vec<&str>=r.blacklist.iter().map(String::as_str).map(str::trim).filter(|s|!s.is_empty()).collect();
        let suffix=if bl.is_empty(){String::new()}else{format!(" ! {}",bl.join(", "))};
        Some(format!("{prefix}{pattern} {}{suffix}",r.replacement))
    }).collect::<Vec<_>>().join("\n")
}

#[cfg(any(windows, target_os = "macos"))]
pub fn parse(text:&str,find:bool)->Result<Vec<LocalRule>,String>{
    parse_with(text,find,false)
}
pub fn parse_with(text:&str,find:bool,allow_bare:bool)->Result<Vec<LocalRule>,String>{
    let mut rules=vec![];
    for (i,line) in text.lines().enumerate(){
        if let Some(rule)=parse_line(line,i+1,find,allow_bare)? {
            rules.push(rule);
        }
    }
    Ok(rules)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn count_bulk_entries(text:&str,find:bool)->usize{
    count_bulk_entries_with(text,find,false)
}
#[cfg(any(windows, target_os = "macos"))]
pub fn count_bulk_entries_with(text:&str,find:bool,allow_bare:bool)->usize{
    text.lines().enumerate().filter(|&(i,line)|matches!(parse_line(line,i+1,find,allow_bare),Ok(Some(_)))).count()
}

fn assign_pass(parsed:&mut [LocalRule],assigned:&mut [bool],pool:&[&LocalRule],used:&mut [bool],predicate:impl Fn(&LocalRule,&LocalRule)->bool){
    for (pi,rule) in parsed.iter_mut().enumerate() {
        if assigned[pi] { continue }
        for (idx,old) in pool.iter().enumerate() {
            if !used[idx] && predicate(old,rule) {
                used[idx]=true;
                assigned[pi]=true;
                rule.id=old.id.clone();
                if !old.name.is_empty() { rule.name=old.name.clone(); }
                rule.note=old.note.clone();
                break;
            }
        }
    }
}

/// 将批量文本编辑结果合并回现有规则表，保护内置规则、另一类别规则及已有自定义规则的名称、备注与未重排位置。
pub fn edited(text:&str,find:bool,current:&[LocalRule])->Result<Vec<LocalRule>,String>{
    edited_with(text,find,false,current)
}
pub fn edited_with(text:&str,find:bool,allow_bare:bool,current:&[LocalRule])->Result<Vec<LocalRule>,String>{
    let mut parsed=parse_with(text,find,allow_bare)?;
    if find {
        let pool:Vec<&LocalRule>=current.iter().filter(|r|!r.builtin && r.is_find_mode()).collect();
        let mut used=vec![false;pool.len()];
        let mut assigned=vec![false;parsed.len()];
        assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.find.trim()==r.find.trim() && o.replacement==r.replacement && o.aliases==r.aliases && o.blacklist==r.blacklist && o.flags==r.flags);
        assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.find.trim()==r.find.trim() && o.replacement==r.replacement);
        assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.find.trim()==r.find.trim());
        let mut out:Vec<LocalRule>=current.iter().filter(|r|!r.is_find_mode() || r.builtin).cloned().collect();
        out.extend(parsed);
        return Ok(out);
    }

    let pool:Vec<&LocalRule>=current.iter().filter(|r|!r.builtin && !r.is_find_mode()).collect();
    let mut used=vec![false;pool.len()];
    let mut assigned=vec![false;parsed.len()];
    assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.pattern==r.pattern && o.flags==r.flags && o.replacement==r.replacement && o.blacklist==r.blacklist);
    assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.pattern==r.pattern && o.flags==r.flags && o.replacement==r.replacement);
    assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.pattern==r.pattern && o.replacement==r.replacement);
    assign_pass(&mut parsed,&mut assigned,&pool,&mut used,|o,r|o.pattern==r.pattern);

    // 按单调游标在原有槽位重建非查找规则：保持全部内置规则顺序，保留未跨槽翻转的自定义正则位置，同时严格遵循文本框顺序。
    let non_find:Vec<&LocalRule>=current.iter().filter(|r|!r.is_find_mode()).collect();
    let mut old_rank=std::collections::HashMap::new();
    for (rank,rule) in non_find.iter().enumerate() {
        if !rule.builtin { old_rank.insert(rule.id.as_str(), rank); }
    }
    let mut out=Vec::with_capacity(current.len()+parsed.len());
    let mut cursor=0usize;
    for (rank,rule) in non_find.iter().enumerate() {
        if rule.builtin {
            out.push((*rule).clone());
            continue;
        }
        if let Some(rel)=parsed[cursor..].iter().position(|r|r.id==rule.id) {
            let pos=cursor+rel;
            let pulls_later=parsed[cursor..pos].iter().any(|r|old_rank.get(r.id.as_str()).is_some_and(|&r_rank|r_rank>rank));
            if !pulls_later {
                out.extend(parsed[cursor..=pos].iter().cloned());
                cursor=pos+1;
            }
        }
    }
    out.extend(parsed[cursor..].iter().cloned());
    out.extend(current.iter().filter(|r|r.is_find_mode()).cloned());
    Ok(out)
}

/// 将字幕过滤规则序列化为纯文本（查找替换 + 正则表达式），便于 TXT 导出与再导入。
#[cfg(any(windows, target_os = "macos"))]
pub fn serialize_filter_text(rules:&[LocalRule])->String{
    let find_text=serialize(rules,true);
    let regex_text=serialize(rules,false);
    match (find_text.is_empty(), regex_text.is_empty()) {
        (true, true) => String::new(),
        (false, true) => find_text,
        (true, false) => regex_text,
        (false, false) => format!("{find_text}\n\n{regex_text}"),
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn normalize_json_rule(raw:&serde_json::Value)->Option<LocalRule>{
    let obj=raw.as_object()?;
    let str_field=|k:&str|->String{ obj.get(k).and_then(|v|v.as_str()).unwrap_or_default().to_owned() };
    let str_list=|k:&str|->Vec<String>{
        obj.get(k).and_then(|v|v.as_array()).map(|arr|{
            arr.iter().filter_map(|v|v.as_str()).map(str::trim).filter(|s|!s.is_empty()).map(str::to_owned).collect()
        }).unwrap_or_default()
    };
    let find={
        let f=str_field("find");
        if !f.is_empty() { f } else { str_field("term") }
    };
    let pattern=str_field("pattern");
    let mode_raw=str_field("mode");
    let is_find=mode_raw=="find" || (mode_raw.is_empty() && !find.is_empty() && pattern.is_empty());
    let flags_raw=obj.get("flags").and_then(|v|v.as_str());
    let flags=match flags_raw {
        Some(f) if is_find && f.trim().is_empty() => "gi".into(),
        Some(f) => f.to_owned(),
        None => if is_find { "gi".into() } else { "g".into() },
    };
    Some(LocalRule {
        id: str_field("id"),
        enabled: obj.get("enabled").and_then(|v|v.as_bool()).unwrap_or(true),
        name: str_field("name"),
        mode: if is_find { "find".into() } else { "regex".into() },
        find: if is_find { find } else { String::new() },
        aliases: if is_find { str_list("aliases") } else { Vec::new() },
        blacklist: str_list("blacklist"),
        pattern: if is_find { String::new() } else { pattern },
        flags,
        replacement: str_field("replacement"),
        builtin: false,
        note: None,
    })
}

/// 导入字幕过滤 TXT 或 JSON 文件，兼容规则数组、完整 `SubtitleFilterConfig` 对象、裸词行、查找替换、正则与停用（`# `）规则。
#[cfg(any(windows, target_os = "macos"))]
pub fn parse_imported_filter(content:&str, file_name:&str)->Result<Vec<LocalRule>,String>{
    let trimmed=content.trim();
    if trimmed.is_empty() { return Ok(Vec::new()) }
    let looks_json=file_name.to_ascii_lowercase().ends_with(".json")
        || trimmed.starts_with('{')
        || trimmed.starts_with('[');
    if looks_json {
        let val=serde_json::from_str::<serde_json::Value>(trimmed)
            .map_err(|e|format!("JSON 格式无效：{e}"))?;
        let arr=val.as_array()
            .or_else(||val.get("rules").and_then(|v|v.as_array()))
            .ok_or_else(||"JSON 缺少有效的 rules 规则数组".to_string())?;
        let rules:Vec<LocalRule>=arr.iter().filter_map(normalize_json_rule).collect();
        let sanitized=sanitize_subtitle_filter_config(SubtitleFilterConfig {
            rules,
            ..SubtitleFilterConfig::default()
        });
        return Ok(sanitized.rules.into_iter().filter(|r|{
            if r.is_find_mode() { !normalize_fuzzy_key(&r.find).is_empty() }
            else { !r.pattern.is_empty() && validate_local_rule(r).is_ok() }
        }).collect());
    }
    let mut regex_rules=Vec::new();
    let mut find_rules=Vec::new();
    for (i,raw_line) in content.lines().enumerate() {
        let line=raw_line.trim();
        if line.is_empty() || line.starts_with("//") { continue }
        let inner=line.strip_prefix('#').map_or(line, str::trim_start);
        if inner.starts_with('/') && split_regex_line(inner).is_some() {
            if let Ok(Some(rule))=parse_line(line,i+1,false,false) {
                regex_rules.push(rule);
            }
        }else if let Ok(Some(rule))=parse_line(line,i+1,true,true) {
            if !normalize_fuzzy_key(&rule.find).is_empty() {
                find_rules.push(rule);
            }
        }
    }
    regex_rules.extend(find_rules);
    Ok(regex_rules)
}

/// 将导入的字幕过滤规则合并到现有规则列表（按模糊键 / 正则模式去重），保护已有规则不被截断，返回 `(合并后列表, 实际导入条数, 达上限略过条数)`。
#[cfg(any(windows, target_os = "macos"))]
pub fn merge_imported_filter_rules(existing:&[LocalRule], imported:Vec<LocalRule>)->(Vec<LocalRule>, usize, usize){
    let mut next=existing.to_vec();
    let mut new_regex:Vec<LocalRule>=Vec::new();
    let mut applied=0usize;
    let mut skipped=0usize;
    for item in imported {
        if item.is_find_mode() {
            let key=normalize_fuzzy_key(&item.find);
            if key.is_empty() { continue }
            if let Some(prev)=next.iter_mut().find(|r|r.is_find_mode() && normalize_fuzzy_key(&r.find)==key) {
                for alias in item.aliases {
                    if !prev.aliases.iter().any(|a|a.eq_ignore_ascii_case(&alias)) {
                        prev.aliases.push(alias);
                    }
                }
                for bl in item.blacklist {
                    if !prev.blacklist.iter().any(|b|b.eq_ignore_ascii_case(&bl)) {
                        prev.blacklist.push(bl);
                    }
                }
                if !item.replacement.is_empty() { prev.replacement=item.replacement; }
                if !item.flags.is_empty() { prev.flags=item.flags; }
                prev.enabled=item.enabled;
                applied+=1;
            }else if next.len()+new_regex.len()<MAX_FILTER_RULES {
                next.push(item);
                applied+=1;
            }else{
                skipped+=1;
            }
        }else if !item.pattern.is_empty() {
            if let Some(prev)=next.iter_mut().find(|r|!r.is_find_mode() && r.pattern==item.pattern && r.flags==item.flags)
                .or_else(||new_regex.iter_mut().find(|r|r.pattern==item.pattern && r.flags==item.flags))
            {
                let id=prev.id.clone();
                *prev=item;
                prev.id=id;
                applied+=1;
            }else if next.len()+new_regex.len()<MAX_FILTER_RULES {
                new_regex.push(item);
                applied+=1;
            }else{
                skipped+=1;
            }
        }
    }
    if !new_regex.is_empty() {
        new_regex.extend(next);
        next=new_regex;
    }
    let cleaned=sanitize_subtitle_filter_config(SubtitleFilterConfig {
        rules: next,
        ..SubtitleFilterConfig::default()
    }).rules;
    (cleaned, applied, skipped)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    #[test]
    fn caption_presets_do_not_change_user_switches_or_retime_remaining_lines(){
        let mut p=Preferences {rules:true,substitutions:"示列 → 示例".into(),..Default::default()};
        upgrade(&mut p);
        let mut track=vec![Cue{start:100,end:500,text:"嗯".into(),speaker:None},Cue{start:700,end:1100,text:"呃，我我想说示列".into(),speaker:Some("1".into())}];
        for preset in &CATALOG.presets{
            adjust(&mut track,&p,Adjustment::Preset(preset)).unwrap();
        }
        assert_eq!(track,vec![Cue{start:700,end:1100,text:"我想说示例".into(),speaker:Some("1".into())}]);
        assert_eq!(p.process("嗯示列").unwrap(),"嗯示例");
        assert_eq!(p.rule_table.iter().filter(|r|r.enabled).count(),1);
    }
    #[test]
    fn bulk_rules_keep_flags_aliases_and_blacklist(){
        let table=parse("# [Aa] AA, AB = X ! skip\n示列 → 示例\n# 纯注释标题",true).unwrap();
        assert_eq!(table.len(),2);
        let saved=parse(&serialize(&table,true),true).unwrap();
        assert_eq!(saved[0].flags,"g");
        assert!(!saved[0].enabled);
        assert_eq!(saved[0].aliases,["AB"]);
        assert_eq!(saved[0].blacklist,["skip"]);
        assert_eq!(run("示列",&saved).unwrap(),"示例");
        let reg=parse("/a(b)/gi => $1\n/foo/ => bar ! keep",false).unwrap();
        assert_eq!(run("AB",&reg).unwrap(),"B");
        assert_eq!(reg[1].flags,"");
        assert_eq!(reg[1].blacklist,["keep"]);
        assert!(parse("/(/g => X",false).is_err());
    }
    #[test]
    fn bulk_edit_preserves_names_order_flags_disabled_builtin_and_other_kind(){
        let mut table=CATALOG.defaults.clone();
        let mut custom_a=new_rule(false);
        custom_a.id="custom-a".into();
        custom_a.name="去时间戳".into();
        custom_a.pattern=r"\[\d+:\d+\]".into();
        custom_a.flags="".into();
        custom_a.replacement="".into();
        custom_a.blacklist=vec!["保留".into()];
        let mut custom_b=new_rule(false);
        custom_b.id="custom-b".into();
        custom_b.name="禁用正则".into();
        custom_b.pattern="foo".into();
        custom_b.flags="gi".into();
        custom_b.replacement="bar".into();
        custom_b.enabled=false;
        let mut find_rule=new_rule(true);
        find_rule.id="find-1".into();
        find_rule.find="克劳德".into();
        find_rule.aliases=vec!["cloud".into()];
        find_rule.replacement="Claude".into();
        find_rule.blacklist=vec!["weather".into()];
        find_rule.flags="g".into();
        find_rule.enabled=false;
        // 把 custom_a 放到第一条内置规则之后，验证顺序保护。
        table.insert(1, custom_a);
        table.push(custom_b);
        table.push(find_rule);

        let text=serialize(&table,false);
        let added=format!("{text}\n/baz/g => qux");
        let next=edited(&added,false,&table).unwrap();
        // 内置规则数量与顺序不变
        let builtins_before:Vec<&str>=table.iter().filter(|r|r.builtin).map(|r|r.id.as_str()).collect();
        let builtins_after:Vec<&str>=next.iter().filter(|r|r.builtin).map(|r|r.id.as_str()).collect();
        assert_eq!(builtins_before,builtins_after);
        // custom_a 仍在位置 1 且保留名称、空标志与黑名单
        assert_eq!(next[1].id,"custom-a");
        assert_eq!(next[1].name,"去时间戳");
        assert_eq!(next[1].flags,"");
        assert_eq!(next[1].blacklist,["保留"]);
        // custom_b 保留禁用态与名称
        let b=next.iter().find(|r|r.id=="custom-b").unwrap();
        assert_eq!(b.name,"禁用正则");
        assert!(!b.enabled);
        // 新规则与查找替换规则均完整保留
        assert!(next.iter().any(|r|r.pattern=="baz" && r.name=="baz"));
        let f=next.iter().find(|r|r.id=="find-1").unwrap();
        assert_eq!(f.aliases,["cloud"]);
        assert_eq!(f.blacklist,["weather"]);
        assert!(!f.enabled);

        // 批量编辑查找替换时，不影响任何正则规则，同时保护已有查找规则 ID、标志与禁用状态。
        let find_text=serialize(&next,true);
        let next2=edited(&format!("{find_text}\n示列 = 示例"),true,&next).unwrap();
        assert_eq!(next2.iter().filter(|r|!r.is_find_mode()).count(),next.iter().filter(|r|!r.is_find_mode()).count());
        let f2=next2.iter().find(|r|r.id=="find-1").unwrap();
        assert_eq!(f2.flags,"g");
        assert!(!f2.enabled);
        assert_eq!(f2.aliases,["cloud"]);
        assert_eq!(f2.blacklist,["weather"]);
    }
    #[test]
    fn legacy_upgrade_handles_invalid_whitespace_and_missing_builtins(){
        let mut bad=Preferences {rules:true,substitutions:"缺少箭头".into(),..Default::default()};
        upgrade(&mut bad);
        assert!(bad.rule_table.is_empty());
        assert_eq!(bad.substitutions,"缺少箭头");
        assert!(bad.apply_rules("测试").is_err());

        let mut blank=Preferences {rule_table:CATALOG.defaults.clone(),substitutions:"   \n  ".into(),..Default::default()};
        upgrade(&mut blank);
        assert!(blank.substitutions.is_empty());

        let mut partial=Preferences {rule_table:CATALOG.defaults[2..].to_vec(),..Default::default()};
        upgrade(&mut partial);
        assert_eq!(partial.rule_table.len(),CATALOG.defaults.len());
        assert_eq!(partial.rule_table[0].id,CATALOG.defaults[0].id);
        assert_eq!(partial.rule_table[1].id,CATALOG.defaults[1].id);

        // 同时存在旧 substitutions 与 rule_table 时，修复后可合并并退出旧版态，且旧正则获得默认名称。
        let mut hybrid=Preferences {rule_table:CATALOG.defaults.clone(),substitutions:"正则:\\d+ → N".into(),..Default::default()};
        upgrade(&mut hybrid);
        assert!(hybrid.substitutions.is_empty());
        let migrated=hybrid.rule_table.last().unwrap();
        assert_eq!(migrated.pattern,"\\d+");
        assert_eq!(migrated.name,"\\d+");
    }
    #[test]
    fn bulk_parse_handles_bang_replacements_decorative_comments_arrow_regex_and_staged_matching(){
        // 感叹号开头的替换词不被误判为黑名单，且空替换词加黑名单仍能往返。
        let find_src="感叹号 = ！\n不等于 = !=\n重要 = !important\n清空 =  ! 保留\n叹号带黑 = ！ ! skip\n# === 专业术语 ===\n# ---> 分组 <---";
        let parsed=parse(find_src,true).unwrap();
        assert_eq!(count_bulk_entries(find_src,true),5);
        assert_eq!(parsed.len(),5);
        assert_eq!(parsed[0].replacement,"！");
        assert!(parsed[0].blacklist.is_empty());
        assert_eq!(parsed[1].replacement,"!=");
        assert_eq!(parsed[2].replacement,"!important");
        assert_eq!(parsed[3].replacement,"");
        assert_eq!(parsed[3].blacklist,["保留"]);
        assert_eq!(parsed[4].replacement,"！");
        assert_eq!(parsed[4].blacklist,["skip"]);
        let rt=parse(&serialize(&parsed,true),true).unwrap();
        assert_eq!(rt[0].replacement,"！");
        assert_eq!(rt[3].replacement,"");
        assert_eq!(rt[3].blacklist,["保留"]);
        assert_eq!(rt[4].replacement,"！");
        assert_eq!(rt[4].blacklist,["skip"]);

        // 正则包含 => 以及注释含 => 不被截断或误报。
        let reg_src="/a=>b/g => x=>y ! keep\n/不等于/g => !=\n# => 常用正则";
        let reg=parse(reg_src,false).unwrap();
        assert_eq!(count_bulk_entries(reg_src,false),2);
        assert_eq!(reg.len(),2);
        assert_eq!(reg[0].pattern,"a=>b");
        assert_eq!(reg[0].replacement,"x=>y");
        assert_eq!(reg[0].blacklist,["keep"]);
        assert_eq!(reg[1].replacement,"!=");

        // 分轮匹配：在同 pattern 原规则上方插入新规则时不抢占原规则 ID、名称与槽位。
        let mut table=CATALOG.defaults.clone();
        let mut orig=new_rule(false);
        orig.id="orig-1".into();
        orig.name="原名称".into();
        orig.pattern="foo".into();
        orig.flags="g".into();
        orig.replacement="bar".into();
        table.insert(1,orig);
        let next=edited("/foo/gi => baz\n/foo/g => bar",false,&table).unwrap();
        let kept=next.iter().find(|r|r.id=="orig-1").unwrap();
        assert_eq!(kept.name,"原名称");
        assert_eq!(kept.flags,"g");
        assert_eq!(kept.replacement,"bar");
    }
    #[test]
    fn subtitle_filter_bare_terms_and_import_export_merge_cleanly(){
        // 裸词批量编辑与黑名单；纯分隔符在 allow_bare 模式下报错且不计入有效词条。
        let bulk="敏感词\n原词, 别名 ! 例外\n替换词 = 替代\n# 注释说明";
        let rules=parse_with(bulk,true,true).unwrap();
        assert_eq!(count_bulk_entries_with(bulk,true,true),3);
        assert_eq!(rules.len(),3);
        assert_eq!(rules[0].find,"敏感词");
        assert_eq!(rules[0].replacement,"");
        assert_eq!(rules[1].find,"原词");
        assert_eq!(rules[1].aliases,["别名"]);
        assert_eq!(rules[1].blacklist,["例外"]);
        assert_eq!(rules[2].replacement,"替代");
        assert!(parse_with("---",true,true).is_err());
        assert_eq!(count_bulk_entries_with("---\n敏感词",true,true),1);

        // TXT 导入导出保留停用规则、保持新正则顺序且不误撞长正则默认名。
        let txt="CCP\n# 停用词 = 替换\n/1[3-9]\\d{9}/g => [手机]\n#/abc/g => [禁用正则]\n/abcdefghijklmnopqrstuvwxyz_one/g => 1\n/abcdefghijklmnopqrstuvwxyz_two/g => 2";
        let imported=parse_imported_filter(txt,"filter.txt").unwrap();
        assert_eq!(imported.len(),6);
        let (merged, applied, skipped)=merge_imported_filter_rules(&rules, imported);
        assert_eq!((applied, skipped), (6, 0));
        assert!(merged.iter().any(|r|r.is_find_mode() && r.find=="停用词" && !r.enabled));
        assert!(merged.iter().any(|r|!r.is_find_mode() && r.pattern=="abc" && !r.enabled));
        let re_pats:Vec<&str>=merged.iter().filter(|r|!r.is_find_mode()).map(|r|r.pattern.as_str()).collect();
        assert_eq!(re_pats, ["1[3-9]\\d{9}", "abc", "abcdefghijklmnopqrstuvwxyz_one", "abcdefghijklmnopqrstuvwxyz_two"]);
        let exported=serialize_filter_text(&merged);
        assert!(exported.contains("# 停用词 = 替换"));
        assert!(exported.contains("# /abc/g => [禁用正则]"));

        // JSON 含 null 字段可容错解析，损坏 JSON 或无 rules 字段报错而不是穿透为裸敏感词。
        let json=r#"{"enabled":true,"rules":[{"mode":"find","find":"c.c.p.","aliases":["别名X"],"blacklist":null,"replacement":"[MASK]"},{"mode":"find","find":"---"}]}"#;
        let from_json=parse_imported_filter(json,"rules.json").unwrap();
        assert_eq!(from_json.len(),1);
        let (merged2, _, _)=merge_imported_filter_rules(&merged, from_json);
        let ccp=merged2.iter().find(|r|r.is_find_mode() && normalize_fuzzy_key(&r.find)=="ccp").unwrap();
        assert_eq!(ccp.replacement,"[MASK]");
        assert_eq!(ccp.aliases,["别名X"]);
        assert!(parse_imported_filter("{bad json", "broken.json").is_err());
        assert!(parse_imported_filter(r#"{"enabled":true}"#, "no-rules.json").is_err());

        // 超出上限时不挤掉已有规则并准确报告略过数。
        let full:Vec<LocalRule>=(0..MAX_FILTER_RULES-1).map(|i|{
            let mut r=new_rule(true);
            r.find=format!("term{i}");
            r
        }).collect();
        let extra=parse_imported_filter("/r1/g => a\n/r2/g => b\n/r3/g => c", "extra.txt").unwrap();
        let (capped, ok_n, skip_n)=merge_imported_filter_rules(&full, extra);
        assert_eq!(capped.len(), MAX_FILTER_RULES);
        assert_eq!((ok_n, skip_n), (1, 2));
        assert!(capped.iter().any(|r|r.find==format!("term{}", MAX_FILTER_RULES-2)));
    }
}
