//! 面向本地 ASR 的轻量中文逆文本规范化（ITN）：
//! 将口语化的中文小数、百分比、年份日期、序数、数量词与纯数字串转为标准阿拉伯数字，
//! 同时避开常见成语、副词和固定搭配，避免把“十分好看”“一起”“星期一”误改成数字。

const CN_DIGITS: &[(char, u64)] = &[
    ('零', 0),
    ('〇', 0),
    ('一', 1),
    ('二', 2),
    ('两', 2),
    ('三', 3),
    ('四', 4),
    ('五', 5),
    ('六', 6),
    ('七', 7),
    ('八', 8),
    ('九', 9),
];

/// 单数字（1~9 / 两）紧跟这些明确度量、时间或技术单位时转为阿拉伯数字。
const MEASURED_UNITS: &[&str] = &[
    "毫秒", "微秒", "纳秒", "分钟", "小时", "摄氏度", "华氏度", "平方公里", "平方米", "立方米",
    "厘米", "毫米", "微米", "纳米", "千米", "公里", "千克", "公斤", "毫升", "赫兹", "千赫",
    "兆赫", "像素", "字节", "千字节", "兆字节", "吉字节", "秒", "周", "月", "年", "号", "日",
    "元", "块", "角", "毛", "米", "克", "斤", "吨", "升", "度", "伏", "瓦", "安", "倍", "折",
    "层", "楼", "排", "列", "页", "章", "节", "条", "项", "版", "代", "级", "档", "帧", "核",
    "位", "次", "遍", "轮", "天", "个", "件", "份", "篇", "句", "字", "词", "行", "段",
    "KB", "MB", "GB", "TB", "Hz", "kHz", "MHz", "GHz", "ms", "px", "fps", "dB",
];

/// 前缀出现这些时间词时，“X点Y”视为时刻（如“下午三点二十”→“下午3点20”），不把“点”写成小数点。
const TIME_PREFIXES: &[&str] = &[
    "早上", "上午", "中午", "下午", "晚上", "凌晨", "傍晚", "夜里", "半夜", "今早", "今晚",
    "明早", "明晚", "昨早", "昨晚", "每天", "今天", "明天", "昨天", "后天", "前天", "大约",
];

/// 绝对不能被改写为阿拉伯数字的固定词/成语片段。
const PROTECTED_WORDS: &[&str] = &[
    "十分", "十足", "十字", "十全", "十拿九稳", "十万火急", "十之八九", "不管三七二十一",
    "千万", "千方百计", "千秋", "千里", "千山万水", "成千上万",
    "万一", "万能", "万物", "万岁", "万分", "万事", "万无一失", "万众一心",
    "百度", "百科", "百姓", "百合", "百货", "百发百中", "百里挑一",
    "一般", "一定", "一起", "一直", "一样", "一些", "一下", "一边", "一切", "一致",
    "一共", "一概", "一律", "一再", "一贯", "一味", "一经", "一旦", "一连", "一并",
    "一齐", "一向", "一时", "一早", "一旁", "一头", "一身", "一手", "一口", "一刀切",
    "一辈子", "一会儿", "一下子", "一方面", "一心一意", "一举两得", "一五一十",
    "一清二楚", "一模一样", "一帆风顺", "一马当先", "一鸣惊人", "一目了然", "一针见血",
    "一步到位", "一蹴而就", "一知半解", "一视同仁", "一如既往", "一气呵成", "一无所有",
    "二氧化碳", "一氧化碳", "三心二意", "三言两语", "三思", "三番两次", "三长两短",
    "四面八方", "四分五裂", "四通八达", "五颜六色", "五湖四海", "五花八门",
    "六神无主", "七上八下", "七嘴八舌", "八九不离十", "九牛一毛", "九死一生",
    "星期一", "星期二", "星期三", "星期四", "星期五", "星期六",
    "周一", "周二", "周三", "周四", "周五", "周六",
    "礼拜一", "礼拜二", "礼拜三", "礼拜四", "礼拜五", "礼拜六",
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十",
    "大一", "大二", "大三", "大四", "高一", "高二", "高三", "研一", "研二", "研三",
    "零散", "零件", "零食", "零钱", "零碎", "零星", "清零", "归零", "凋零",
    "两旁", "两侧", "两边", "两头", "两手", "两口子", "两者", "两全", "两难", "两极",
    "两点", "一点", "有点", "差点", "早点", "晚点", "快点", "慢点", "重点", "亮点",
    "特点", "优点", "缺点", "差点儿", "一点儿", "一点点",
    "几个", "几天", "几年", "几月", "几周", "几次", "几秒", "几分", "几十", "几百", "几千", "几万",
    "十几", "二十几", "三十几", "四十几", "五十几", "六十几", "七十几", "八十几", "九十几",
    "一个人", "一个劲", "一个样",
];

fn cn_digit(c: char) -> Option<u64> {
    CN_DIGITS
        .iter()
        .find_map(|&(ch, val)| (ch == c).then_some(val))
}

fn is_pure_digit(c: char) -> bool {
    cn_digit(c).is_some()
}

fn is_cn_num_char(c: char) -> bool {
    is_pure_digit(c) || matches!(c, '十' | '百' | '千' | '万' | '亿')
}

/// 标记每个字符是否落入受保护固定词中，保护区间内的汉字不参与 ITN。
fn build_protected_mask(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![false; chars.len()];
    let text: String = chars.iter().collect();
    // 字节偏移到字符下标的映射
    let mut byte_to_char = vec![0usize; text.len() + 1];
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        for offset in 0..ch.len_utf8() {
            byte_to_char[bi + offset] = ci;
        }
        byte_to_char[bi + ch.len_utf8()] = ci + 1;
    }
    for &word in PROTECTED_WORDS {
        let mut search_from = 0;
        while let Some(pos) = text[search_from..].find(word) {
            let start_byte = search_from + pos;
            let end_byte = start_byte + word.len();
            let start_ci = byte_to_char[start_byte];
            let end_ci = byte_to_char[end_byte];
            // 特例：「一点五」「两点三」属于小数，不被“一点/两点”屏蔽。
            if matches!(word, "一点" | "两点")
                && chars
                    .get(end_ci)
                    .is_some_and(|&next| is_pure_digit(next) && next != '两')
            {
                search_from = end_byte;
                continue;
            }
            // 特例：「零点三」「零点五」等小数不受“零”保护，而保护表里不含“零点”。
            for slot in &mut mask[start_ci..end_ci] {
                *slot = true;
            }
            search_from = end_byte;
        }
    }
    mask
}

/// 解析标准中文整数（如 `零`、`十五`、`二百零五`、`三千五`、`两万五千`、`一亿二千万`）。
/// 返回 `None` 表示不是合法的中文整数结构（例如孤立的 `百`、`千`、`万`、`亿`）。
fn parse_cn_integer(chars: &[char]) -> Option<u64> {
    if chars.is_empty() {
        return None;
    }
    // 纯逐位数字串（不含十百千万亿），如 `二零二六`、`零`、`三`
    if chars.iter().all(|&c| is_pure_digit(c)) {
        if chars.len() == 1 {
            return cn_digit(chars[0]);
        }
        // 多位逐位串里不能出现 `两`（如“一两”不是 12）
        if chars.contains(&'两') {
            return None;
        }
        let mut value = 0u64;
        for &c in chars {
            value = value.checked_mul(10)?.checked_add(cn_digit(c)?)?;
        }
        return Some(value);
    }

    // 孤立位值词如 "百" "千" "万" "亿" 不算数字；但 "十" 可以算 10（"十五"、"十"）。
    if chars.len() == 1 && matches!(chars[0], '百' | '千' | '万' | '亿') {
        return None;
    }

    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut current: Option<u64> = None;
    let mut last_unit: u64 = 0;
    let mut had_zero = false;

    for (idx, &ch) in chars.iter().enumerate() {
        if let Some(d) = cn_digit(ch) {
            if d == 0 {
                had_zero = true;
                current = None;
                continue;
            }
            if current.is_some() {
                // 同一段内连续两个非零数字且中间无位值，不是标准读数（如“三五天”）
                return None;
            }
            // 口语省略尾位：如 “二百五”=250、“三千五”=3500、“两万五”=25000
            if idx + 1 == chars.len() && !had_zero && last_unit >= 100 {
                let implied = last_unit / 10;
                if last_unit >= 10_000 {
                    total = total.checked_add(d.checked_mul(implied)?)?;
                } else {
                    section = section.checked_add(d.checked_mul(implied)?)?;
                }
                return total.checked_add(section);
            }
            current = Some(d);
            had_zero = false;
            continue;
        }
        let unit = match ch {
            '十' => 10u64,
            '百' => 100,
            '千' => 1000,
            '万' => 10_000,
            '亿' => 100_000_000,
            _ => return None,
        };
        if unit >= 10_000 {
            let sec_val = section.checked_add(current.take().unwrap_or(0))?;
            if sec_val == 0 && total == 0 {
                // 孤立 “万” / “亿” 前无数字
                return None;
            }
            if unit == 100_000_000 {
                total = total
                    .checked_add(sec_val)?
                    .checked_mul(unit)?;
            } else {
                total = total.checked_add(sec_val.checked_mul(unit)?)?;
            }
            section = 0;
            last_unit = unit;
            had_zero = false;
        } else {
            let num = match current.take() {
                Some(n) => n,
                None if unit == 10 && section == 0 && total == 0 && !had_zero => 1,
                None if unit == 10 && had_zero => 1,
                None => return None,
            };
            section = section.checked_add(num.checked_mul(unit)?)?;
            last_unit = unit;
            had_zero = false;
        }
    }
    let tail = current.unwrap_or(0);
    total.checked_add(section)?.checked_add(tail)
}

fn ends_with_any(prefix: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| prefix.ends_with(suffix))
}

fn starts_with_measured_unit(chars: &[char], idx: usize) -> Option<&'static str> {
    let rest: String = chars[idx..chars.len().min(idx + 5)].iter().collect();
    MEASURED_UNITS
        .iter()
        .copied()
        .find(|unit| rest.starts_with(unit))
}

fn format_digits_verbatim(chars: &[char]) -> Option<String> {
    let mut out = String::with_capacity(chars.len());
    for &c in chars {
        if c == '两' {
            return None;
        }
        let d = cn_digit(c)?;
        out.push(char::from(b'0' + d as u8));
    }
    Some(out)
}

/// 判断是否应转换孤立或带单位的单个数字（避开自然汉语中的“一个”“一天”等误伤）。
fn should_convert_single_digit(
    ch: char,
    chars: &[char],
    idx: usize,
    out: &str,
) -> bool {
    let next_idx = idx + 1;
    let next = chars.get(next_idx).copied();
    let prev = idx.checked_sub(1).and_then(|p| chars.get(p).copied());

    // 紧跟「点」组成时刻（九点 / 九点半 / 九点十五分）：除「一点」「两点」外转换
    if next == Some('点') && !matches!(ch, '一' | '两') {
        return true;
    }
    // 前面是「第」（如 第二、第三；保留“第一”在非明确编号场景时也可转，但“第1/第2/第3”很常见；
    // 为防“第一次/第一个”别扭，只对 >=2 或紧跟 步/条/项/版/章/节/行/页/名/位/层/楼 转）
    if prev == Some('第') {
        if ch != '一' {
            return true;
        }
        if matches!(
            next,
            Some('步' | '条' | '项' | '版' | '章' | '节' | '行' | '页' | '名' | '位' | '层' | '楼' | '代' | '级' | '排' | '列')
        ) {
            return true;
        }
    }
    // 范围表达式：如 “一到两个”、“三至五秒”、“二到三分钟”
    if matches!(next, Some('到' | '至' | '或')) {
        if let Some(&after_range) = chars.get(next_idx + 1) {
            if is_cn_num_char(after_range) || after_range.is_ascii_digit() {
                return true;
            }
        }
    }
    if matches!(prev, Some('到' | '至' | '~' | '-'))
        && out
            .chars()
            .rev()
            .nth(1)
            .is_some_and(|c| c.is_ascii_digit())
    {
        return true;
    }
    // 明确度量/时间/技术单位
    if let Some(unit) = starts_with_measured_unit(chars, next_idx) {
        // “一”/“两” 搭配日常量词 “个/天/年/次/遍/句/字/词/行/段/件/份/篇” 保留汉字更自然；
        // 但搭配明确物理/时间/技术单位（秒/分钟/小时/米/厘米/GB/MB/元/块/号/月/楼等）转为数字。
        if matches!(ch, '一' | '两')
            && matches!(
                unit,
                "个" | "天" | "年" | "次" | "遍" | "句" | "字" | "词" | "行" | "段" | "件" | "份" | "篇" | "轮" | "条" | "项" | "位" | "代"
            )
        {
            return false;
        }
        return true;
    }
    false
}

/// 对中文语音识别文本执行确定性数字 ITN（逆文本规范化）。
pub(crate) fn apply_chinese_itn(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let protected = build_protected_mask(&chars);
    let len = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;

    while i < len {
        if protected[i] {
            out.push(chars[i]);
            i += 1;
            continue;
        }

        // 1. 百分比 / 千分比：「百分之X」「千分之X」（含小数，如 百分之零点五 → 0.5%，千分之五 → 5‰）
        if i + 3 < len
            && ((chars[i] == '百' && chars[i + 1] == '分' && chars[i + 2] == '之')
                || (chars[i] == '千' && chars[i + 1] == '分' && chars[i + 2] == '之'))
        {
            let symbol = if chars[i] == '百' { '%' } else { '‰' };
            if let Some((num_str, end)) = parse_number_or_decimal(&chars, &protected, i + 3, &out, true) {
                out.push_str(&num_str);
                out.push(symbol);
                i = end;
                continue;
            }
        }

        // 2. 负数：「负」+ 数字或小数（如 负三点五 → -3.5，避开“负责”“负担”“负面”等）
        if chars[i] == '负' && i + 1 < len && !protected[i + 1] && is_cn_num_char(chars[i + 1]) {
            if let Some((num_str, end)) = parse_number_or_decimal(&chars, &protected, i + 1, &out, true) {
                out.push('-');
                out.push_str(&num_str);
                i = end;
                continue;
            }
        }

        // 3. 四位年份：「二零二六年」/「一九九八年」→ 2026年 / 1998年
        if i + 4 < len
            && chars[i + 4] == '年'
            && !protected[i..i + 4].iter().any(|&p| p)
            && chars[i..i + 4].iter().all(|&c| is_pure_digit(c) && c != '两')
        {
            if let Some(year) = format_digits_verbatim(&chars[i..i + 4]) {
                out.push_str(&year);
                out.push('年');
                i += 5;
                continue;
            }
        }

        // 4. 数字 / 小数 / 版本号 / 时刻
        if is_cn_num_char(chars[i]) {
            if let Some((num_str, end)) = parse_number_or_decimal(&chars, &protected, i, &out, false) {
                out.push_str(&num_str);
                i = end;
                continue;
            }
            // 未命中转换的连续纯数字约数（如“三五天”“七八个”“一两个”）整体原样保留，避免推进到第二字被拆开误改。
            let mut end = i;
            while end < len && !protected[end] && is_pure_digit(chars[end]) {
                end += 1;
            }
            if end - i == 2 && chars.get(end) != Some(&'点') {
                for &c in &chars[i..end] {
                    out.push(c);
                }
                i = end;
                continue;
            }
        }

        out.push(chars[i]);
        i += 1;
    }

    out
}

/// 尝试从 `start` 解析一个中文数字或小数（如 `零点三`、`二点零点二`、`一百五十`、`十五`、`九点` 中的 `九`）。
/// `force_single` 为 true 时（例如前有“负”）允许无单位单数字转换。
fn parse_number_or_decimal(
    chars: &[char],
    protected: &[bool],
    start: usize,
    out_so_far: &str,
    force_single: bool,
) -> Option<(String, usize)> {
    let len = chars.len();
    let mut end = start;
    while end < len && !protected[end] && is_cn_num_char(chars[end]) {
        end += 1;
    }
    if end == start {
        return None;
    }
    let slice = &chars[start..end];

    // 检查是否构成小数或版本号：`<int>点<pure_digits>(点<pure_digits>)*`
    let dot_pos = end;
    let is_time_context = ends_with_any(out_so_far, TIME_PREFIXES)
        || (dot_pos + 1 < len && matches!(chars[dot_pos + 1], '半' | '刻' | '整' | '钟'));

    if dot_pos < len && chars[dot_pos] == '点' && !is_time_context {
        // 检查 `点` 之后是否紧跟纯逐位数字，且后面不是“分/刻/钟”（时刻如 九点十五分 不变小数）
        let mut frac_segments: Vec<String> = Vec::new();
        let mut cursor = dot_pos;
        while cursor < len && chars[cursor] == '点' {
            let f_start = cursor + 1;
            let mut f_end = f_start;
            while f_end < len
                && !protected[f_end]
                && is_pure_digit(chars[f_end])
                && chars[f_end] != '两'
            {
                f_end += 1;
            }
            if f_end == f_start {
                break;
            }
            // 若紧跟 十/百/千/万/分/刻/钟，说明是时刻（如 “三点十五分”“九点二十”中的二十）而非小数
            if f_end < len && matches!(chars[f_end], '十' | '百' | '千' | '万' | '分' | '刻' | '钟') {
                frac_segments.clear();
                break;
            }
            let digits = format_digits_verbatim(&chars[f_start..f_end])?;
            frac_segments.push(digits);
            cursor = f_end;
        }
        if !frac_segments.is_empty() {
            let int_val = parse_cn_integer(slice)?;
            let mut result = int_val.to_string();
            for seg in frac_segments {
                result.push('.');
                result.push_str(&seg);
            }
            return Some((result, cursor));
        }
    }

    // 情况 A：单个汉字数字（如 `三`、`五`、`零`）
    if slice.len() == 1 {
        let ch = slice[0];
        if !is_pure_digit(ch) {
            // 单独的 `十`（如 `十秒`、`十个`、`十点`、`百分之十`）
            if ch == '十'
                && (force_single
                    || starts_with_measured_unit(chars, end).is_some()
                    || chars.get(end) == Some(&'点')
                    || matches!(chars.get(end), Some('到' | '至')))
            {
                return Some(("10".into(), end));
            }
            return None;
        }
        // 单独 `零` 不在小数里且无 force_single/明确单位时不乱转
        if ch == '零' && !force_single && starts_with_measured_unit(chars, end).is_none() {
            return None;
        }
        if force_single || should_convert_single_digit(ch, chars, start, out_so_far) {
            return Some((cn_digit(ch)?.to_string(), end));
        }
        return None;
    }

    // 情况 B：纯逐位数字串（无十百千万亿），例如 `一二三四`（≥3 位）或 `一三八零零一三八零零零`
    if slice.iter().all(|&c| is_pure_digit(c)) {
        // 两位纯数字如 “三五”“七八”“一二” 通常是约数（三五天、七八个），不拼成 35 / 78；
        // 3 位及以上纯数字串按逐位输出（如 123、10086、13800138000）。
        if slice.len() >= 3 && !slice.contains(&'两') {
            return Some((format_digits_verbatim(slice)?, end));
        }
        // 但如果本身在“百分之/千分之/负”后面或明确时刻后（九点零五 → 9点05），允许 2 位前导零转换
        if slice.len() == 2 && slice[0] == '零' && !slice.contains(&'两') && out_so_far.ends_with('点') {
            return Some((format_digits_verbatim(slice)?, end));
        }
        return None;
    }

    // 情况 C：带位值（十/百/千/万/亿）的标准中文整数
    // 若紧跟「点」且是小数已在上方处理；这里处理纯整数，如 十五、二百五十、三千五百、两万
    // 避开约数「三五十」「一两百」：parse_cn_integer 会因连续两个数字返回 None。
    // 避开“三万”前无歧义，但对 “亿/万” 整倍数保留简洁写法还是全展开？
    // 常规口述中 “一百五十”→150、“两千”→2000、“三万五”→35000；若为 >= 10000 的整万/整亿如 “三万”→“3万”、“两亿”→“2亿”更符合中文阅读习惯。
    if let Some(last) = slice.last().copied() {
        if matches!(last, '万' | '亿') && slice.len() >= 2 {
            let prefix = &slice[..slice.len() - 1];
            if !prefix.iter().any(|&c| matches!(c, '万' | '亿')) {
                if let Some(prefix_val) = parse_cn_integer(prefix) {
                    return Some((format!("{prefix_val}{last}"), end));
                }
            }
        }
    }

    let val = parse_cn_integer(slice)?;
    // 保护常见口语中“十”紧跟非单位字的误伤已经由 PROTECTED_WORDS 拦下（十分/十足/十字/十全）
    let _ = dot_pos;
    Some((val.to_string(), end))
}

#[cfg(test)]
mod tests {
    use super::apply_chinese_itn;

    #[test]
    fn converts_spoken_decimals_and_ranges() {
        assert_eq!(
            apply_chinese_itn("需要等大概零点三到零点五秒再说话"),
            "需要等大概0.3到0.5秒再说话"
        );
        assert_eq!(apply_chinese_itn("圆周率是三点一四一五九"), "圆周率是3.14159");
        assert_eq!(apply_chinese_itn("温度是负三点五度"), "温度是-3.5度");
        assert_eq!(apply_chinese_itn("版本升级到二点零点二"), "版本升级到2.0.2");
        assert_eq!(apply_chinese_itn("一点五倍速"), "1.5倍速");
    }

    #[test]
    fn converts_percentages_years_dates_and_times() {
        assert_eq!(apply_chinese_itn("准确率达到百分之九十九点五"), "准确率达到99.5%");
        assert_eq!(apply_chinese_itn("千分之五的误差"), "5‰的误差");
        assert_eq!(
            apply_chinese_itn("二零二六年十二月十三日"),
            "2026年12月13日"
        );
        assert_eq!(
            apply_chinese_itn("开放时间早上九点至下午五点"),
            "开放时间早上9点至下午5点"
        );
        assert_eq!(apply_chinese_itn("下午三点二十开会"), "下午3点20开会");
        assert_eq!(apply_chinese_itn("早上九点半出发"), "早上9点半出发");
    }

    #[test]
    fn converts_cardinals_and_digit_sequences() {
        assert_eq!(apply_chinese_itn("一共一百五十块钱"), "一共150块钱");
        assert_eq!(apply_chinese_itn("延迟两百六十毫秒"), "延迟260毫秒");
        assert_eq!(apply_chinese_itn("大概三千五百人"), "大概3500人");
        assert_eq!(apply_chinese_itn("前面一到两个字"), "前面1到2个字");
        assert_eq!(apply_chinese_itn("验证码是一二三四五六"), "验证码是123456");
        assert_eq!(apply_chinese_itn("有五万名用户"), "有5万名用户");
    }

    #[test]
    fn preserves_chinese_idioms_and_natural_prose() {
        for sentence in [
            "我们一起去看看吧",
            "这个界面十分好看",
            "星期一上午开会",
            "一点也不卡顿",
            "千万别忘了保存",
            "万一出错怎么办",
            "一心一意做好产品",
            "一个人安静地写代码",
            "用百度搜一下",
            "二氧化碳浓度",
            "三五天后再看",
        ] {
            assert_eq!(apply_chinese_itn(sentence), sentence, "不应误改：{sentence}");
        }
    }
}
