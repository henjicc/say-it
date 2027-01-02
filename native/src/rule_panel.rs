use super::*;
use crate::application::{
    local_rules_engine::{ApplyOptions, apply_local_rules, validate_local_rule},
    local_rules_schema::{
        LocalRule, MAX_FILTER_FILE_BYTES, MAX_FILTER_REPLACEMENT_CHARS, MAX_FILTER_RULES,
        normalize_fuzzy_key, sanitize_subtitle_filter_config,
    },
};
use crate::rules::{self, CATALOG};

#[derive(Clone, Copy, PartialEq)]
enum Target { Dictation, SubtitleFilter }

impl Target {
    fn rules(self, p: &application::Preferences) -> &[LocalRule] {
        match self {
            Self::Dictation => &p.rule_table,
            Self::SubtitleFilter => &p.subtitle_filter.rules,
        }
    }
    fn rules_mut(self, p: &mut application::Preferences) -> &mut Vec<LocalRule> {
        match self {
            Self::Dictation => &mut p.rule_table,
            Self::SubtitleFilter => &mut p.subtitle_filter.rules,
        }
    }
    fn finish_edit(self, p: &mut application::Preferences) {
        if self == Self::SubtitleFilter {
            p.subtitle_filter = sanitize_subtitle_filter_config(std::mem::take(&mut p.subtitle_filter));
        }
    }
    fn allow_bare(self) -> bool { self == Self::SubtitleFilter }
}

#[derive(Clone, Copy)]
struct List {
    s: Studio,
    target: Target,
    expanded: Signal<Option<String>>,
    bulk: Signal<Option<bool>>,
    confirm_reset: Signal<bool>,
    /// 整体替换规则表（恢复默认 / 批量保存）时递增，用独立原子计数脱离 signal 销毁顺序，作废未提交旧草稿。
    revision: Stored<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    query: Signal<String>,
    limit: Signal<usize>,
}

fn commit_rule_draft_if_current(
    captured_rev: u64,
    current_rev: u64,
    p: &mut application::Preferences,
    target: Target,
    rule_id: &str,
    read: fn(&LocalRule) -> String,
    write: fn(&mut LocalRule, String),
    next: String,
) -> Result<bool, String> {
    if captured_rev != current_rev {
        return Ok(false);
    }
    apply_rule_field_edit(p, target, rule_id, read, write, next)
}

fn apply_rule_field_edit(
    p: &mut application::Preferences,
    target: Target,
    rule_id: &str,
    read: fn(&LocalRule) -> String,
    write: fn(&mut LocalRule, String),
    next: String,
) -> Result<bool, String> {
    let Some(idx) = target.rules(p).iter().position(|r| r.id == rule_id) else {
        return Ok(false);
    };
    let mut rule = target.rules(p)[idx].clone();
    if read(&rule) == next {
        return Ok(false);
    }
    write(&mut rule, next);
    if target == Target::SubtitleFilter
        && rule.is_find_mode()
        && !rule.find.trim().is_empty()
        && normalize_fuzzy_key(&rule.find).is_empty()
    {
        return Err("查找词至少需要包含一个有效文字或字母数字".into());
    }
    validate_local_rule(&rule)?;
    target.rules_mut(p)[idx] = rule;
    target.finish_edit(p);
    Ok(true)
}
#[derive(Clone, Copy)]
struct Item {
    list: List,
    i: usize,
    id: Stored<String>,
}
impl Item {
    fn read<T:Default>(self,get:impl FnOnce(&LocalRule)->T)->T{
        self.list.s.prefs.with(|p|self.list.target.rules(p).get(self.i).filter(|r|self.id.with(|id|id==&r.id)).map(get).unwrap_or_default())
    }
    fn change(self,set:impl FnOnce(&mut LocalRule)){
        self.list.s.prefs.update(|p|{
            if let Some(r)=self.list.target.rules_mut(p).get_mut(self.i).filter(|r|self.id.with(|id|id==&r.id)){
                set(r);
                self.list.target.finish_edit(p);
            }
        })
    }
    fn field(self,name:&'static str,read:fn(&LocalRule)->String,write:fn(&mut LocalRule,String))->View{
        let draft=signal(None::<String>);
        let error=signal(String::new());
        let revision_arc = self.list.revision.get();
        let captured_rev = revision_arc.load(std::sync::atomic::Ordering::Acquire);
        let revision_commit = revision_arc.clone();
        let rule_id = self.id.get();
        let rule_id_commit = rule_id.clone();
        let commit=move||{
            let Some(next)=draft.get_untracked() else{return};
            let current_rev = revision_commit.load(std::sync::atomic::Ordering::Acquire);
            let mut result = Ok(false);
            self.list.s.prefs.update(|p| {
                result = commit_rule_draft_if_current(
                    captured_rev,
                    current_rev,
                    p,
                    self.list.target,
                    &rule_id_commit,
                    read,
                    write,
                    next,
                );
            });
            match result {
                Ok(_) => {
                    draft.set(None);
                    error.set(String::new());
                }
                Err(e) => error.set(e),
            }
        };
        let s_cleanup = self.list.s;
        let target_cleanup = self.list.target;
        cleanup(move || {
            let current_rev = revision_arc.load(std::sync::atomic::Ordering::Acquire);
            if let Some(Some(next)) = draft.try_get() {
                s_cleanup.prefs.update(|p| {
                    let _ = commit_rule_draft_if_current(
                        captured_rev,
                        current_rev,
                        p,
                        target_cleanup,
                        &rule_id,
                        read,
                        write,
                        next,
                    );
                });
            }
        });
        let is_regex = name == "正则表达式";
        let is_mono = is_regex || name == "留空 = 删除";
        let commit_submit = commit.clone();
        view().flex_1().min_w(px(0.)).child(
            editor(name,name.to_owned(),28.,move||draft.get().unwrap_or_else(||self.read(read)),move|v|{error.set(String::new());draft.set(Some(v.into()))})
            .when(is_mono, |v| v.font_family(MONO_FONT))
            .when(is_regex, |v| {
                v.border_color(move || -> AdaptiveColor {
                    let invalid = !error.with(String::is_empty)
                        || self.read(|r| validate_local_rule(r).is_err());
                    rgb(if invalid { theme().err } else { theme().edge }).into()
                })
            })
            .text_size(px(12.)).py(px(3.)).px(px(9.)).rounded(px(6.)).on_blur(commit).on_submit(move|_:&str|commit_submit()))
        .child(when(move||!error.with(String::is_empty),move||text(move||crate::i18n::t(&error.get()).into_owned()).text_size(px(12.)).text_color(rgb(theme().err))))
    }
    fn flag(self,flag:char,title:&'static str)->View{
        let flip=move||self.change(|r|{
            if r.is_find_mode() && flag=='i' {
                r.flags=if r.flags.contains('i'){"g"}else{"gi"}.into();
            }else if r.flags.contains(flag){
                r.flags.retain(|v|v!=flag)
            }else{
                r.flags.push(flag)
            }
        });
        view().flex_row().items_center().gap(px(4.)).child(checkbox(title,move||self.read(|r|r.flags.contains(flag)),flip))
            .child(action(title,flip).px(px(2.)).child(line(title,12.,theme().muted)))
    }
    fn remove(self)->View{
        crate::widgets::danger_icon_button("删除规则","M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15M10 10v7m4-7v7",16.,move||{
            let id = self.id.get();
            self.list.reset();
            self.list.s.prefs.update(|p|{
                let list = self.list.target.rules_mut(p);
                if let Some(idx) = list.iter().position(|r| r.id == id && !r.builtin) {
                    list.remove(idx);
                    self.list.target.finish_edit(p);
                }
            });
        })
    }
    fn details(self,find:bool,builtin:bool)->View{
        let t=theme();
        let skip=self.field("上下文黑名单（可选，逗号分隔，命中任一词就跳过本条规则）",|r|r.blacklist.join(", "),|r,v|r.blacklist=rules::terms(&v));
        let base=view().gap(px(7.)).pl(px(30.)).pb(px(12.));
        if find{
            return base.flex_row().child(self.field("别名（逗号分隔）",|r|r.aliases.join(", "),|r,v|r.aliases=rules::terms(&v))).child(skip)
        }
        base.child(self.field("规则名称",|r|r.name.clone(),|r,v|r.name=v))
            .child(view().flex_row().items_center().gap(px(8.)).child(self.field("正则表达式",|r|r.pattern.clone(),|r,v|r.pattern=v)).child(line("替换为",12.,t.muted))
                .child(self.field("留空 = 删除",|r|r.replacement.clone(),|r,v|r.replacement=v)))
            .child(skip)
            .child(view().flex_row().flex_wrap().gap(px(8.)).items_center().ml(px(-9.))
                .child(self.flag('g',"全局")).child(self.flag('i',"忽略大小写")).child(self.flag('m',"多行")).child(view().flex_1())
                .child(secondary("↑",move||self.list.shift(self.i,false)).w(px(26.)).h(px(26.)).px(px(0.)).disabled(move||self.list.adjacent(self.i,false).is_none()))
                .child(secondary("↓",move||self.list.shift(self.i,true)).w(px(26.)).h(px(26.)).px(px(0.)).disabled(move||self.list.adjacent(self.i,true).is_none()))
                .child(self.remove().disabled(builtin)))
    }
    fn row(self,find:bool,builtin:bool)->View{
        let t=theme();
        let open=move||self.list.expanded.with(|v|v.as_deref().is_some_and(|id|self.id.with(|cur|cur==id)));
        let expand=move||{reveal();self.list.expanded.set((!untracked(open)).then(||self.id.get()))};
        let check=checkbox("启用规则",move||self.read(|r|r.enabled),move||self.change(|r|r.enabled=!r.enabled));
        let main=view().flex_row().items_center().gap(px(10.)).min_h(px(42.)).ml(px(-9.)).child(check);
        let replace_placeholder = if self.list.target == Target::SubtitleFilter {
            "留空使用默认遮挡"
        } else {
            "替换为"
        };
        let main=if find{
            main.child(self.field("查找词，例如 克劳德",|r|r.find.clone(),|r,v|r.find=v))
                .child(line("→",13.,t.subtle))
                .child(self.field(replace_placeholder,|r|r.replacement.clone(),|r,v|r.replacement=v))
                .child(self.flag('i',"Aa").tooltip(tip("忽略大小写")))
                .child(dynamic(move||{
                    let active=open()||self.read(|r|!r.aliases.is_empty()||!r.blacklist.is_empty());
                    action("别名与上下文黑名单",expand).tooltip(tip("别名与上下文黑名单"))
                        .px(px(0.)).w(px(30.)).child(glyph("M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3M14 2v4M8 10v4M16 18v4",if active{t.accent}else{t.muted},16.))
                }))
                .child(self.remove())
        }else{
            let note=untracked(||self.read(|r|r.note.clone()));
            main.child(action("编辑正则规则",expand).flex_1().min_w(px(0.)).justify_start().px(px(0.)).h(px(42.)).gap(px(10.))
                .child(text(move||self.read(|r|if r.name.is_empty(){crate::i18n::t("（未命名规则）").into_owned()}else{crate::i18n::t(&r.name).into_owned()}))
                    .font_family(FONT).text_size(px(13.)).text_color(move||rgb(if self.read(|r|r.enabled){t.fg}else{t.subtle})).min_w(px(0.)).truncate())
                .when(builtin,|v|v.child(view().flex_none().rounded(px(4.)).px(px(6.)).py(px(2.)).bg(t.strong_bg()).child(line("内置",10.,t.subtle))))
                .child(when(move||self.read(|r|validate_local_rule(r).is_err()),move||line("正则无效",11.,t.err).flex_none()))
                .child(view().flex_1())
                .child(view().transition_transform().duration(duration(180.)).rotate(move||deg(if open(){90.}else{0.})).child(glyph(NEXT,t.faint,11.)))
                .when_some(note,|v,n|v.tooltip(tip(n))))
        };
        view().child(main).child(when(open,move||self.details(find,builtin)))
            .when(find,|v|v.child(when(move||!open()&&self.read(|r|!r.aliases.is_empty()||!r.blacklist.is_empty()),move||
                text(move||self.read(|r|{
                    let mut summary=vec![];
                    if !r.aliases.is_empty(){summary.push(crate::i18n::t(&format!("别名：{}",r.aliases.join("、"))).into_owned())}
                    if !r.blacklist.is_empty(){summary.push(crate::i18n::t(&format!("黑名单：{}",r.blacklist.join("、"))).into_owned())}
                    summary.join("　")
                })).ml(px(28.)).text_size(px(11.)).text_color(rgb(t.subtle)).truncate())))
    }
}
impl List{
    fn reset(self){ self.expanded.set(None); }
    fn add(self,find:bool){
        if self.target == Target::SubtitleFilter
            && self.s.prefs.with_untracked(|p| p.subtitle_filter.rules.len() >= MAX_FILTER_RULES)
        {
            self.s.message.set(format!("字幕过滤规则最多 {MAX_FILTER_RULES} 条"));
            return;
        }
        self.reset();
        self.query.set(String::new());
        let created=rules::new_rule(find);
        let new_id=created.id.clone();
        let mut pos=0;
        self.s.prefs.update(|p|{
            let rules=self.target.rules_mut(p);
            pos=if find{rules.len()}else{rules.iter().rposition(|r|!r.is_find_mode()).map_or(0,|i|i+1)};
            rules.insert(pos,created);
        });
        if !find{self.expanded.set(Some(new_id))}
        else{self.limit.set((pos+1).max(50))}
    }
    fn adjacent(self,i:usize,down:bool)->Option<usize>{
        self.s.prefs.with(|p|{
            let list=self.target.rules(p);
            if down{(i+1..list.len()).find(|&n|!list[n].is_find_mode())}
            else{(0..i.min(list.len())).rev().find(|&n|!list[n].is_find_mode())}
        })
    }
    fn shift(self,i:usize,down:bool){
        if let Some(j)=self.adjacent(i,down){
            self.s.prefs.update(|p|self.target.rules_mut(p).swap(i,j));
        }
    }
    fn section(self,find:bool)->View{
        let t=theme();
        let shown=computed(move||{
            let q=if find{self.query.get().trim().to_lowercase()}else{String::new()};
            self.s.prefs.with(|p|self.target.rules(p).iter().enumerate().filter(|(_,r)|r.is_find_mode()==find && (q.is_empty()||
                [&r.find,&r.replacement].into_iter().chain(&r.aliases).chain(&r.blacklist).any(|s|s.to_lowercase().contains(&q))))
                .map(|(i,r)|(i,r.id.clone(),r.builtin)).collect::<Vec<_>>())
        });
        let count=computed(move||self.s.prefs.with(|p|self.target.rules(p).iter().filter(|r|r.is_find_mode()).count()));
        let total=computed(move||self.s.prefs.with(|p|self.target.rules(p).len()));
        let control=move|label:&str,path:&str,f:Box<dyn Fn()>|secondary_face(action(label,f))
            .h(px(28.)).child(glyph(path,t.fg,14.)).child(line(label,12.,t.fg));
        let filter_mode=self.target==Target::SubtitleFilter;
        view().gap(px(2.)).child(dynamic(move||{
            if find{
                let heading = group(&if count.get()>0{format!("查找替换（{} 条）",count.get())}else{"查找替换".into()})
                    .pt(px(if filter_mode { 20. } else { 3. }));
                if filter_mode {
                    view().flex_row().items_center().child(heading.flex_1())
                        .child(view().flex_row().items_center().gap(px(4.)).pt(px(16.))
                            .child(tool("导入规则（TXT / JSON）","M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3",move||import_filter_rules(self.s)))
                            .child(tool("导出规则（TXT / JSON）","M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M17 8l-5-5-5 5M12 3v12",move||export_filter_rules(self.s))
                                .disabled(move||total.get()==0)))
                } else {
                    heading
                }
            } else {
                group("正则规则").pt(px(if filter_mode { 28. } else { 39. })).pb(px(8.))
            }
        })).when(find,|v|v.child(when(move||count.get()>10,move||
            editor("搜索查找替换",move||format!("搜索 {} 条查找替换词条…",count.get()),32.,move||self.query.get(),move|v|{
            self.query.set(v.into());self.limit.set(50)
        }))))
        .child(dynamic(move||{
            let items=shown.get();
            let limit=if find{self.limit.get()}else{items.len()};
            let rest=items.len().saturating_sub(limit);
            view().gap(px(2.)).children(items.into_iter().take(limit).map(|(i,id,builtin)|{
                Item{list:self,i,id:stored(id)}.row(find,builtin)
            })).when(rest>0,|v|v.child(secondary(&format!("显示更多（还有 {rest} 条）"),move||self.limit.update(|v|*v+=50))))
        }))
        .child(view().flex_row().flex_wrap().items_center().pt(px(8.)).gap(px(8.))
            .child(control(if find{"添加查找替换"}else{"添加正则规则"},"M5 12h14M12 5v14",Box::new(move||self.add(find))))
            .child(control(if find{"批量文本编辑"}else{"批量编辑正则"},"M5 2h10l4 4v16H5zM8 11h8M8 15h8M8 19h5M14 2v5h5",Box::new(move||{self.bulk.set(Some(find))})))
            .when(!find && !filter_mode,|v|v.child(view().flex_1()).child(
                action("恢复内置默认",move||{
                    self.confirm_reset.set(true);
                })
                .h(px(28.))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgba((t.err << 8) | 0x55))
                .bg(rgba((t.err << 8) | 0x16))
                .hover(move |v| v.bg(rgba((t.err << 8) | 0x24)))
                .child(line("恢复内置默认", 12., t.err))
            )))
    }
    fn bulk_editor(self,find:bool)->AnyElement{
        let t=theme();
        let tab=signal(usize::from(!find));
        let allow_bare=self.target.allow_bare();
        let original=[true,false].map(|kind|self.s.prefs.with_untracked(|p|rules::serialize(self.target.rules(p),kind)));
        let drafts=original.map(signal);
        let error=signal(String::new());
        let close=move||self.bulk.set(None);
        let apply=move||{
            let i=tab.get_untracked();
            let text=drafts[i].get_untracked();
            let original=self.s.prefs.with_untracked(|p|rules::serialize(self.target.rules(p),i==0));
            if text==original{close();return}
            let next=match self.s.prefs.with_untracked(|p|rules::edited_with(&text,i==0,allow_bare,self.target.rules(p))){Ok(v)=>v,Err(e)=>{error.set(e);return}};
            if self.target==Target::SubtitleFilter && next.len()>MAX_FILTER_RULES {
                error.set(format!("字幕过滤规则最多 {MAX_FILTER_RULES} 条（当前 {} 条），请删减后再保存。", next.len()));
                return
            }
            // 先递增修订号作废外层所有未提交旧草稿，防止后续卸载 cleanup 把旧值反写覆盖批量结果。
            self.revision
                .with(|rev| rev.fetch_add(1, std::sync::atomic::Ordering::AcqRel));
            self.reset();
            self.s.prefs.update(|p|{
                *self.target.rules_mut(p)=next;
                self.target.finish_edit(p);
            });
            close()
        };
        let reset=move||{error.set(String::new())};
        let prev_focus = capture_focus_origin();
        let modal_ref = element_ref();
        restore_focus_on_unmount(modal_ref, prev_focus);
        let start = if self.s.preview || reduce_motion() { 1. } else { 0. };
        let scrim = animated_value(start);
        let phase = animated_value(start);
        let offset = animated_value((1. - start) * 8.);
        if start < 1. {
            let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
            let _ = scrim.timing(1., duration(160.), ease);
            let _ = phase.timing(1., duration(180.), ease);
            let _ = offset.timing(0., duration(180.), ease);
        }
        let title=if allow_bare{"批量文本编辑字幕过滤规则"}else{"批量文本编辑本地规则"};
        overlay().element_ref(&modal_ref).absolute().inset(px(0.)).items_center().justify_center().p(px(20.)).on_cancel(close)
        .child(view().absolute().inset(px(0.)).bg(rgba(if dark(){0x000000ad}else{0x0f172a4d})).bind_opacity(&scrim).on_press(close))
        .child(view().role(AccessibilityRole::Dialog).label(crate::i18n::t(title).into_owned()).w_full().max_w(px(672.)).max_h(relative(1.)).bg(t.overlay_bg()).when(t.glass, |v| v.backdrop_blur(px(12.))).rounded(px(10.)).border_1().border_color(rgb(t.edge)).shadow(menu_shadow())
            .bind_opacity(&phase).bind_scale(&phase.mul(0.025).add(0.975)).bind_translate_y(&offset)
            .child(view().flex_row().items_center().px(px(20.)).h(px(54.)).border_b_1().border_color(rgb(t.line))
                .child(line(title,15.,t.fg).font_weight(FontWeight::BOLD).flex_1()).child(tool("关闭",CLOSE,close)))
            .child(view().min_h(px(0.)).gap(px(12.)).p(px(20.))
                .child(fitted_segments(&["查找替换（热词/别名/黑名单）","自定义正则"],move||tab.get(),move|i|{reset();tab.set(i)}))
                .child(dynamic(move||{
                    let i=tab.get();
                    let hint=if i==0 {
                        if allow_bare {
                            "每行一条　敏感词 或 原词1, 别名2 = 替换词 ! 黑名单词（留空替换词或仅填词条即使用默认遮挡；# 原词 = 替换 为停用，[Aa] 开头区分大小写）。"
                        }else{
                            "每行一条　原词1, 别名2 = 替换词 ! 黑名单词1, 黑名单词2（# 开头为停用，[Aa] 开头表示区分大小写）。可直接粘贴数千条热词表。"
                        }
                    }else{"/正则表达式/gi => 替换内容 ! 上下文黑名单　　# 停用"};
                    let placeholder=if i==0 {
                        if allow_bare {
                            "// 示例\n敏感词\n原词, 别名 = 替换词 ! 例外词"
                        }else{
                            "// 示例\n克劳德, cloud = Claude ! weather, 天气\n[Aa] Go = Go语言"
                        }
                    }else{"// 示例\n/\\bfoo\\b/gi => bar ! keepfoo"};
                    view().min_h(px(0.)).gap(px(10.)).child(line(hint,12.,t.subtle))
                        .child(editor("批量文本编辑",placeholder.to_owned(),242.,move||drafts[i].get(),move|v|{reset();drafts[i].set(v.into())}).font_family(MONO_FONT).text_size(px(12.)))
                }))
                .child(when(move||!error.with(String::is_empty),move||text(move||crate::i18n::t(&error.get()).into_owned()).text_size(px(12.)).text_color(rgb(t.err)))))
            .child(view().flex_row().items_center().gap(px(8.)).px(px(20.)).h(px(54.)).border_t_1().border_color(rgb(t.line))
                .child(text(move||crate::i18n::t(&format!("{}：{} 条",if tab.get()==0{"有效词条"}else{"自定义正则"},drafts[tab.get()].with(|v|rules::count_bulk_entries_with(v,tab.get()==0,allow_bare)))).into_owned()).text_size(px(12.)).text_color(rgb(t.subtle)).flex_1())
                .child(secondary("取消",close).h(px(26.)))
                .child(button("应用保存",true,apply).h(px(26.)))))
        .into_element()
    }
}
fn import_filter_rules(s: Studio) {
    use nsh_core::file_dialog::{FileFilter, OpenDialog};
    s.spawn_app(async move {
        let dialog = OpenDialog::files().filter(FileFilter::new("规则文件", ["txt", "json"]));
        let files = match pick_paths(dialog).await {
            Ok(Some(files)) => files,
            Ok(None) => return,
            Err(e) => {
                s.message.set(format!("导入规则失败：{e}"));
                return;
            }
        };
        let Some(path) = files.into_iter().next() else {
            return;
        };
        let file_name = path
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("filter.txt")
            .to_owned();
        let read = nsh_core::element::blocking(move || -> Result<String, String> {
            let meta = std::fs::metadata(&path).map_err(|e| format!("读取文件失败：{e}"))?;
            if meta.len() > MAX_FILTER_FILE_BYTES {
                return Err(format!("规则文件体积超出上限（{} KB）", MAX_FILTER_FILE_BYTES / 1024));
            }
            std::fs::read_to_string(&path).map_err(|e| format!("读取文件失败：{e}"))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let content = match read {
            Ok(v) => v,
            Err(e) => {
                s.message.set(format!("导入规则失败：{e}"));
                return;
            }
        };
        let imported = match rules::parse_imported_filter(&content, &file_name) {
            Ok(v) => v,
            Err(e) => {
                s.message.set(format!("导入规则失败：{e}"));
                return;
            }
        };
        if imported.is_empty() {
            s.message.set("未在该文件中解析出有效的过滤规则".into());
            return;
        }
        let mut applied = 0usize;
        let mut skipped = 0usize;
        s.prefs.update(|p| {
            let (next, ok_n, skip_n) =
                rules::merge_imported_filter_rules(&p.subtitle_filter.rules, imported);
            p.subtitle_filter.rules = next;
            applied = ok_n;
            skipped = skip_n;
        });
        if applied == 0 {
            s.message.set(format!("已达 {MAX_FILTER_RULES} 条规则上限，未导入新规则"));
        } else if skipped > 0 {
            s.message.set(format!("已导入 {applied} 条过滤规则（达 {MAX_FILTER_RULES} 条上限，略过 {skipped} 条）"));
        } else {
            s.message.set(format!("已导入 {applied} 条过滤规则"));
        }
    });
}
fn export_filter_rules(s: Studio) {
    use nsh_core::file_dialog::{FileFilter, SaveDialog};
    let config = s.prefs.with_untracked(|p| p.subtitle_filter.clone());
    if config.rules.is_empty() {
        return;
    }
    s.spawn_app(async move {
        let dialog = SaveDialog::new()
            .file_name("sayit-subtitle-filter.txt")
            .filter(FileFilter::new("TXT", ["txt"]))
            .filter(FileFilter::new("JSON", ["json"]));
        let path = match pick_save_path(dialog).await {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(e) => {
                s.message.set(format!("导出规则失败：{e}"));
                return;
            }
        };
        let is_json = path
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
        let data = if is_json {
            match serde_json::to_string_pretty(&config) {
                Ok(v) => v,
                Err(e) => {
                    s.message.set(format!("导出规则失败：{e}"));
                    return;
                }
            }
        } else {
            rules::serialize_filter_text(&config.rules)
        };
        match nsh_core::element::blocking(move || std::fs::write(path, data)).await {
            Ok(Ok(())) => s.message.set("规则已导出".into()),
            Ok(Err(e)) => s.message.set(format!("导出规则失败：{e}")),
            Err(e) => s.message.set(format!("导出规则失败：{e}")),
        }
    });
}
fn trial(s:Studio, target:Target)->View{
    let t=theme();
    let default_sample=if target==Target::SubtitleFilter {
        "输入一句包含大小写、符号变体或手机号的测试字幕，实时查看过滤结果。"
    } else {
        "嗯那个，我我想说的是，这个功能其实挺好的额。"
    };
    let sample=signal(default_sample.to_string());
    let output=signal(String::new());
    let error=signal(String::new());
    let epoch=signal(0u64);
    effect(move||{
        let (rules, mask_mode, custom_mask)=s.prefs.with(|p| match target {
            Target::Dictation => (p.rule_table.clone(), String::new(), String::new()),
            Target::SubtitleFilter => (
                p.subtitle_filter.rules.clone(),
                p.subtitle_filter.mask_mode.clone(),
                p.subtitle_filter.custom_mask.clone(),
            ),
        });
        let text=sample.get();
        let id=epoch.get_untracked()+1;
        epoch.set(id);
        spawn(async move{
            timer(std::time::Duration::from_millis(180)).await;
            if epoch.try_get()!=Some(id){return}
            let result=nsh_core::element::blocking(move|| match target {
                Target::Dictation => rules::run(&text,&rules),
                Target::SubtitleFilter => apply_local_rules(
                    &text,
                    &rules,
                    &ApplyOptions::subtitle_filter(&mask_mode, &custom_mask, false, false),
                ),
            }).await.map_err(|e|e.to_string()).and_then(|r|r);
            if epoch.try_get()!=Some(id){return}
            match result{
                Ok(value)=>{error.set(String::new());output.set(value)}
                Err(e)=>{output.set(String::new());error.set(e)}
            }
        });
    });
    view().gap(px(8.)).child(group("试运行"))
        .child(line("输入",12.,t.subtle))
        .child(editor("试运行输入",String::new(),90.,move||sample.get(),move|v|sample.set(v.into())))
        .child(line("输出",12.,t.subtle))
        .child(editor("试运行输出",String::new(),90.,move||output.get(),|_|{}).readonly(true).bg(t.canvas_bg()))
        .child(when(move||!error.with(String::is_empty),move||text(move||crate::i18n::t(&error.get()).into_owned()).text_size(px(12.)).text_color(rgb(t.err))))
}
fn legacy(s:Studio)->View{
    let t=theme();
    let raw=signal(s.prefs.with_untracked(|p|p.substitutions.clone()));
    let issue=signal(s.prefs.with_untracked(|p|p.text_rules().err().unwrap_or_default()));
    view().gap(px(8.)).child(group("查找替换"))
        .child(line("旧版替换表存在格式错误，请修正后保存转换为新版规则表。",12.,t.muted))
        .child(editor("本地规则","查找 → 替换\n正则:表达式 → 替换".to_string(),180.,move||raw.get(),move|v|{issue.set(String::new());raw.set(v.into())}))
        .child(when(move||!issue.with(String::is_empty),move||text(move||crate::i18n::t(&issue.get()).into_owned()).text_color(rgb(t.err)).text_size(px(12.))))
        .child(view().flex_row().gap(px(8.)).child(button("保存并转换",true,move||{
            let mut draft=s.prefs.get_untracked();
            draft.substitutions=raw.get_untracked();
            match draft.text_rules(){
                Err(e)=>issue.set(e),
                Ok(_)=>{issue.set(String::new());rules::upgrade(&mut draft);s.prefs.set(draft)}
            }
        })))
}
pub fn panel(s:Studio, dictation:bool)->View{
    let old=computed(move||s.prefs.with(|p|!p.substitutions.trim().is_empty()));
    let off=move||dictation && !old.get() && !s.prefs.with(|p|p.rules);
    view().transition_opacity().duration(duration(FAST)).opacity(move||if off(){0.45f32}else{1.})
        .pointer_events(move||if off(){PointerEvents::None}else{PointerEvents::Auto})
        .disabled(off)
        .child(dynamic(move||{
            if old.get(){return legacy(s)}
            let popup=s.preview.then(||std::env::args().nth(11)).flatten();
            let open=match popup.as_deref(){
                Some("ruleedit")=>s.prefs.with_untracked(|p|p.rule_table.first().map(|r|r.id.clone())),
                Some("rulefind")=>s.prefs.with_untracked(|p|p.rule_table.iter().find(|r|r.is_find_mode()).map(|r|r.id.clone())),
                _=>None
            };
            let list=List{s,target:Target::Dictation,expanded:signal(open),bulk:signal((popup.as_deref()==Some("rulebulk")).then_some(true)),confirm_reset:signal(false),revision:stored(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0))),query:signal(String::new()),limit:signal(50)};
            view().child(list.section(true)).child(list.section(false)).child(trial(s,Target::Dictation))
                .child(dynamic(move||match list.bulk.get(){
                    Some(find)=>list.bulk_editor(find),
                    None=>view().into_element()
                }))
                .child(dynamic(move || {
                    if !list.confirm_reset.get() {
                        return view().into_element();
                    }
                    confirm_modal_overlay(
                        "恢复内置默认",
                        "确认恢复为内置默认规则吗？这会清空你添加的所有自定义规则（包含查找替换和正则规则），且无法撤销。",
                        "恢复内置默认",
                        true,
                        move || {
                            list.confirm_reset.set(false);
                            // 先递增修订号作废所有未提交旧草稿，避免卸载 cleanup 把旧值写回刚恢复的内置默认规则。
                            list.revision
                                .with(|rev| rev.fetch_add(1, std::sync::atomic::Ordering::AcqRel));
                            list.reset();
                            list.s.prefs.update(|p| {
                                p.rule_table = CATALOG.defaults.clone();
                            });
                        },
                        move || list.confirm_reset.set(false),
                    )
                }))
        }))
}

pub fn subtitle_filter(s: Studio, compact: bool) -> View {
    let t = theme();
    let popup = s.preview.then(|| std::env::args().nth(11)).flatten();
    let list = List {
        s,
        target: Target::SubtitleFilter,
        expanded: signal(None),
        bulk: signal((popup.as_deref() == Some("filterbulk")).then_some(true)),
        confirm_reset: signal(false),
        revision: stored(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0))),
        query: signal(String::new()),
        limit: signal(50),
    };
    let mask_draft = signal(None::<String>);
    let commit_mask = move || {
        let Some(raw) = mask_draft.get_untracked() else {
            return;
        };
        let trimmed: String = raw.trim().chars().take(MAX_FILTER_REPLACEMENT_CHARS).collect();
        if !trimmed.is_empty() {
            s.prefs.update(|p| {
                if p.subtitle_filter.custom_mask != trimmed {
                    p.subtitle_filter.custom_mask = trimmed;
                }
            });
        }
        mask_draft.set(None);
    };
    cleanup(move || {
        if let Some(Some(raw)) = mask_draft.try_get() {
            let trimmed: String = raw.trim().chars().take(MAX_FILTER_REPLACEMENT_CHARS).collect();
            if !trimmed.is_empty() {
                s.prefs.update(|p| {
                    if p.subtitle_filter.custom_mask != trimmed {
                        p.subtitle_filter.custom_mask = trimmed;
                    }
                });
            }
        }
    });
    let scope_item = move |label: &'static str, read: fn(&application::Preferences) -> bool, toggle: fn(&mut application::Preferences)| {
        let flip = move || s.prefs.update(toggle);
        view()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(checkbox(label, move || s.prefs.with(read), flip))
            .child(action(label, flip).px(px(2.)).child(line(label, 13., t.fg)))
    };
    view()
        .when(!compact, |v| v.child(group("过滤设置")))
        .child(
            row(
                "启用词语过滤",
                switch(
                    "启用词语过滤",
                    move || s.prefs.with(|p| p.subtitle_filter.enabled),
                    move || {
                        reveal();
                        s.prefs.update(|p| p.subtitle_filter.enabled = !p.subtitle_filter.enabled);
                    },
                ),
            )
            .tooltip(tip("在字幕显示或推送到 OBS 前，本地实时执行查找替换与正则规则。查找替换支持大小写、全半角与词内分隔符变体匹配。")),
        )
        .child(when(
            move || s.prefs.with(|p| p.subtitle_filter.enabled),
            move || {
                slide(
                    view()
                        .child(
                            row(
                                "过滤范围",
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(14.))
                                    .child(scope_item(
                                        "原文",
                                        |p| p.subtitle_filter.filter_original,
                                        |p| p.subtitle_filter.filter_original = !p.subtitle_filter.filter_original,
                                    ))
                                    .child(scope_item(
                                        "译文",
                                        |p| p.subtitle_filter.filter_translation,
                                        |p| p.subtitle_filter.filter_translation = !p.subtitle_filter.filter_translation,
                                    )),
                            )
                            .tooltip(tip("可分别控制是否过滤原文与译文；双语模式下彼此独立生效。")),
                        )
                        .child(
                            crate::picker::dropdown(s, crate::picker::Picker::FilterMask).tooltip(tip("查找替换规则的“替换为”留空时使用此默认方式；星号遮挡自动对齐词长（3–6 个星号）。")),
                        )
                        .child(when(
                            move || s.prefs.with(|p| p.subtitle_filter.mask_mode == "custom"),
                            move || {
                                slide(
                                    row(
                                        "默认替换词",
                                        editor(
                                            "默认替换词",
                                            "[已屏蔽]".to_owned(),
                                            30.,
                                            move || {
                                                mask_draft.get().unwrap_or_else(|| {
                                                    s.prefs.with(|p| p.subtitle_filter.custom_mask.clone())
                                                })
                                            },
                                            move |v| mask_draft.set(Some(v.into())),
                                        )
                                        .w(px(210.))
                                        .text_size(px(13.))
                                        .on_blur(commit_mask)
                                        .on_submit(move |_: &str| commit_mask()),
                                    ),
                                    -4.,
                                    true,
                                    180.,
                                )
                            },
                        ))
                        .child(
                            row(
                                "流式防闪烁遮挡",
                                switch(
                                    "流式防闪烁遮挡",
                                    move || s.prefs.with(|p| p.subtitle_filter.holdback_enabled),
                                    move || {
                                        s.prefs.update(|p| {
                                            p.subtitle_filter.holdback_enabled = !p.subtitle_filter.holdback_enabled
                                        })
                                    },
                                ),
                            )
                            .tooltip(tip("识别或流式翻译进行中若句尾出现多词或缩写屏蔽词的前半段，暂缓露出直到确认未命中，避免直播画面短暂闪现敏感词。")),
                        ),
                    -4.,
                    true,
                    180.,
                )
            },
        ))
        .child(
            line(
                "在字幕显示或推送到 OBS 前，本地实时执行查找替换与正则规则。下方规则可随时提前配置，开启总开关后立即生效。",
                12.,
                t.subtle,
            )
            .pt(px(6.))
            .line_height(nsh_core::LineHeight::Multiple(1.5)),
        )
        .child(list.section(true))
        .child(list.section(false))
        .when(!compact, |v| v.child(trial(s, Target::SubtitleFilter)))
        .child(dynamic(move || match list.bulk.get() {
            Some(find) => list.bulk_editor(find),
            None => view().into_element(),
        }))
}

pub fn optimize(s:Studio, doc:crate::state::Document)->View{
    let t=theme();
    let shown=signal(s.preview && std::env::args().nth(11).as_deref()==Some("presets"));
    let close=move||shown.set(false);
    let disabled=move||s.page_locked(Page::Captions) || doc.track.with(Vec::is_empty);
    let main=move||{
        if disabled() { return }
        if s.prefs.with_untracked(|p|!p.substitutions.trim().is_empty() || p.rule_table.iter().any(|r|r.enabled)){
            close();
            s.adjust_captions(rules::Adjustment::Enabled);
        }else{shown.set(true)}
    };
    let arrow=action("选择本地优化预设",move||shown.update(|v|*v=!*v)).w(px(24.)).px(px(0.)).h(px(28.)).disabled(disabled)
        .child(view().transition_transform().duration(duration(FAST)).rotate(move||deg(if shown.get(){180.}else{0.})).child(glyph(DOWN,t.subtle,12.)));
    let key=if cfg!(target_os="macos"){"⌘Z"}else{"Ctrl+Z"};
    view().flex_row().items_center()
        .child(action("本地优化",main).pr(px(6.)).h(px(28.)).disabled(disabled)
            .tooltip(tooltip_box(text(move||{
                let raw = if doc.track.with(Vec::is_empty) { "当前没有可优化的字幕".into() }
                else {
                    s.prefs.with(|p|{
                        if !p.substitutions.trim().is_empty() {
                            match p.text_rules() {
                                Ok(list) if !list.is_empty() => format!("立即运行 {} 条已启用的本地规则（{key} 可撤销）", list.len()),
                                Ok(_) => "尚未启用本地规则，点击右侧箭头选择快捷预设".into(),
                                Err(_) => "旧版替换表存在格式错误，请前往「管理本地规则」修复".into(),
                            }
                        } else {
                            let enabled=p.rule_table.iter().filter(|r|r.enabled).count();
                            if enabled>0 { format!("立即运行 {enabled} 条已启用的本地规则（{key} 可撤销）") }
                            else { "尚未启用本地规则，点击右侧箭头选择快捷预设".into() }
                        }
                    })
                };
                crate::i18n::t(&raw).into_owned()
            }).font_family(FONT).text_size(px(12.)).line_height(nsh_core::LineHeight::Multiple(1.45)).text_color(rgb(t.fg))))
            .child(glyph("M3 18l14-14 3 3L6 21zM12 9l3 3M6 2v6M3 5h6M18 14v6M15 17h6",t.muted,14.))
            .child(line("本地优化",12.,t.fg)))
        .child(crate::timeline::menu(s,shown,arrow,false,224.,move||{
            let count=s.prefs.with_untracked(|p|{
                if !p.substitutions.trim().is_empty() {
                    p.text_rules().map(|list|list.iter().filter(|r|rules::custom(r)).count()).unwrap_or(0)
                }else{
                    p.rule_table.iter().filter(|r|rules::custom(r)).count()
                }
            });
            view().child(line("快捷预设",11.,t.subtle).mx(px(10.)).my(px(4.)))
                .children(CATALOG.presets.iter().map(move|preset|{
                    let custom=preset.id=="custom-find";
                    let path=match preset.id.as_str(){
                        "fillers"=>"M9 20l-6-6 11-11 7 7-10 10zM7 10l7 7M10 20h11",
                        "stutter"=>icon_path(Page::Settings),
                        "punctuation"=>"M3 13v4h18v-4",
                        _=>"M3 3h8v8H3zM13 13h8v8h-8zM7 14v4h3M14 7h4V4",
                    };
                    action(&preset.label,move||{close();s.adjust_captions(rules::Adjustment::Preset(preset))})
                        .gap(px(8.)).h(px(28.)).disabled(custom&&count==0)
                        .child(glyph(path,t.fg,14.)).child(line(&preset.label,12.,t.fg).flex_1())
                        .when(custom,|v|v.child(line(format!("{count} 条"),11.,t.subtle)))
                        .tooltip(tip(&preset.description))
                }))
                .child(view().my(px(4.)).h(px(1.)).bg(rgb(t.line)))
                .child(action("管理本地规则",move||{close();s.modal.set(Some((Page::Lexicon,1)))}).justify_start().gap(px(8.)).h(px(28.))
                    .child(glyph(icon_path(Page::Settings),t.muted,14.)).child(line("管理本地规则…",12.,t.muted)))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_field_edit_commits_valid_changes_and_rejects_invalid_regex() {
        let mut p = application::Preferences {
            rule_table: vec![LocalRule {
                id: "r1".into(),
                name: "测试正则".into(),
                pattern: "foo".into(),
                replacement: "bar".into(),
                flags: "g".into(),
                enabled: true,
                ..Default::default()
            }],
            ..Default::default()
        };

        // 合法编辑立即写入（供失焦与卸载 cleanup 共用）
        assert_eq!(
            apply_rule_field_edit(
                &mut p,
                Target::Dictation,
                "r1",
                |r| r.replacement.clone(),
                |r, v| r.replacement = v,
                "baz".into(),
            ),
            Ok(true)
        );
        assert_eq!(p.rule_table[0].replacement, "baz");

        // 非法正则被拦截且保留原值
        assert!(
            apply_rule_field_edit(
                &mut p,
                Target::Dictation,
                "r1",
                |r| r.pattern.clone(),
                |r, v| r.pattern = v,
                "[unclosed".into(),
            )
            .is_err()
        );
        assert_eq!(p.rule_table[0].pattern, "foo");

        // 恢复内置默认或批量保存递增 revision 后，旧草稿卸载回调必须作废，绝不写回覆盖
        let rev = std::sync::atomic::AtomicU64::new(1);
        let captured_rev = rev.load(std::sync::atomic::Ordering::Acquire);
        // 正常关闭弹窗（revision 未变）：草稿正常保存
        assert_eq!(
            commit_rule_draft_if_current(
                captured_rev,
                rev.load(std::sync::atomic::Ordering::Acquire),
                &mut p,
                Target::Dictation,
                "r1",
                |r| r.replacement.clone(),
                |r, v| r.replacement = v,
                "saved-on-close".into(),
            ),
            Ok(true)
        );
        assert_eq!(p.rule_table[0].replacement, "saved-on-close");

        // 模拟「恢复默认」/「批量保存」：先递增 revision 再重置规则表
        rev.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        p.rule_table[0].replacement = "default-or-bulk".into();
        // 随后旧行内组件卸载触发 cleanup，携带旧 captured_rev：必须作废不覆盖
        assert_eq!(
            commit_rule_draft_if_current(
                captured_rev,
                rev.load(std::sync::atomic::Ordering::Acquire),
                &mut p,
                Target::Dictation,
                "r1",
                |r| r.replacement.clone(),
                |r, v| r.replacement = v,
                "stale-draft".into(),
            ),
            Ok(false)
        );
        assert_eq!(p.rule_table[0].replacement, "default-or-bulk");
    }
}