const SUMMARY_MIN_SAMPLES: u64 = 10;
const SUMMARY_MIN_ENTRIES: u64 = 5;
const MAX_SUMMARY_SAMPLES: usize = 30;
const SUMMARY_INSTRUCTION: &str = "你负责从用户明确确认的文本修改中提炼保守、可验证的写作偏好。";

fn preference_prompt(samples: &[Value]) -> Result<String, String> {
    Ok(format!(
        "请仅根据以下已确认的局部修改，总结稳定、可复用的表达偏好。不要推断身份、职业或敏感属性。\n\
         返回严格 JSON：{{\"summary\":\"一句简洁偏好说明\",\"preferences\":[{{\"instruction\":\"偏好\",\"evidenceCount\":1,\"confidence\":\"high|medium\"}}],\"avoid\":[\"应避免的行为\"]}}。\n\
         样本：{}",
        serde_json::to_string(samples).map_err(|error| error.to_string())?
    ))
}

fn extract_json(value: &str) -> Result<Value, String> {
    let trimmed = value.trim();
    let candidate = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|value| value.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    serde_json::from_str(candidate).map_err(|error| format!("偏好总结返回格式无效：{error}"))
}

fn validate_preference_profile(value: &Value, sample_count: usize) -> Result<String, String> {
    let object = value.as_object().ok_or("偏好总结必须是 JSON 对象")?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "summary" | "preferences" | "avoid"))
    {
        return Err("偏好总结包含未知字段".into());
    }
    let summary = object
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.chars().count() <= 500)
        .ok_or("偏好总结缺少有效 summary")?;
    let preferences = object
        .get("preferences")
        .and_then(Value::as_array)
        .ok_or("偏好总结缺少 preferences 数组")?;
    if preferences.len() > 20 {
        return Err("偏好总结包含过多偏好项".into());
    }
    for preference in preferences {
        let item = preference.as_object().ok_or("偏好项必须是对象")?;
        let instruction = item
            .get("instruction")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.chars().count() <= 300)
            .ok_or("偏好项缺少有效 instruction")?;
        let _ = instruction;
        let evidence_count = item
            .get("evidenceCount")
            .and_then(Value::as_u64)
            .ok_or("偏好项缺少 evidenceCount")?;
        if evidence_count == 0 || evidence_count > sample_count as u64 {
            return Err("偏好项 evidenceCount 超出本次证据范围".into());
        }
        if !matches!(
            item.get("confidence").and_then(Value::as_str),
            Some("high" | "medium")
        ) {
            return Err("偏好项 confidence 无效".into());
        }
    }
    let avoid = object
        .get("avoid")
        .and_then(Value::as_array)
        .ok_or("偏好总结缺少 avoid 数组")?;
    if avoid.len() > 20
        || avoid.iter().any(|item| {
            item.as_str()
                .is_none_or(|value| value.trim().is_empty() || value.trim().chars().count() > 300)
        })
    {
        return Err("偏好总结的 avoid 内容无效".into());
    }
    Ok(summary.to_owned())
}
