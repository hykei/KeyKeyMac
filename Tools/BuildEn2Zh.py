#!/usr/bin/env python3
"""
BuildEn2Zh.py
Builds DataTables/En2Zh.cin (the `翻譯` English -> Traditional Chinese input method table)
with ~3,800 high-frequency everyday English words (Oxford 3000 + top Collins/BNC/FRQ everyday words).

Permissive upstream sources:
  - skywind3000/ECDICT (`ecdict.csv`, MIT License)
  - BYVoid/OpenCC (`STPhrases.txt`, `STCharacters.txt`, `HKVariants.txt`, Apache-2.0)
"""

import csv
import os
import pathlib
import re
import sys
import urllib.request

OPENCC_COMMIT = "4a864b33bb70ebd3254a05e332e8a8c64d3895b5"
ECDICT_URL = "https://raw.githubusercontent.com/skywind3000/ECDICT/master/ecdict.csv"
OPENCC_URLS = {
    "STPhrases.txt": f"https://raw.githubusercontent.com/BYVoid/OpenCC/{OPENCC_COMMIT}/data/dictionary/STPhrases.txt",
    "STCharacters.txt": f"https://raw.githubusercontent.com/BYVoid/OpenCC/{OPENCC_COMMIT}/data/dictionary/STCharacters.txt",
    "HKVariants.txt": f"https://raw.githubusercontent.com/BYVoid/OpenCC/{OPENCC_COMMIT}/data/dictionary/HKVariants.txt",
}

TARGET_WORD_COUNT = 3800
MAX_CANDS_PER_WORD = 6

# Curated core everyday words so the #1 candidate is always crisp, natural Traditional Chinese.
CURATED_CORE: dict[str, list[str]] = {
    "good": ["好", "良好", "不錯", "好的", "優秀"],
    "yes": ["是的", "是", "對", "好的", "沒錯"],
    "no": ["不", "不是", "沒有", "否", "不要"],
    "not": ["不", "不是", "沒有", "非"],
    "he": ["他"],
    "she": ["她"],
    "it": ["它", "牠", "這", "那"],
    "i": ["我"],
    "me": ["我"],
    "my": ["我的"],
    "mine": ["我的"],
    "you": ["你", "您", "你們"],
    "your": ["你的", "您的", "你們的"],
    "we": ["我們"],
    "us": ["我們"],
    "our": ["我們的"],
    "they": ["他們", "她們", "它們"],
    "them": ["他們", "她們", "它們"],
    "their": ["他們的", "她們的"],
    "his": ["他的"],
    "her": ["她的", "她"],
    "its": ["它的"],
    "this": ["這", "這個"],
    "that": ["那", "那個"],
    "these": ["這些"],
    "those": ["那些"],
    "here": ["這裏", "這邊"],
    "there": ["那裏", "那邊"],
    "who": ["誰"],
    "what": ["什麼", "甚麼"],
    "where": ["哪裏", "邊度"],
    "when": ["何時", "什麼時候", "當"],
    "why": ["為什麼", "為何"],
    "how": ["如何", "怎麼", "怎樣"],
    "which": ["哪個", "哪一個"],
    "ok": ["好", "好的", "可以", "沒問題"],
    "okay": ["好", "好的", "可以", "沒問題"],
    "hello": ["你好", "哈囉", "喂"],
    "hi": ["嗨", "你好"],
    "bye": ["再見", "拜拜"],
    "goodbye": ["再見", "告別"],
    "please": ["請", "麻煩", "拜託"],
    "thank": ["感謝", "謝謝", "多謝"],
    "thanks": ["謝謝", "多謝", "感謝", "唔該"],
    "sorry": ["對不起", "抱歉", "唔好意思"],
    "welcome": ["歡迎", "不客氣"],
    "and": ["和", "與", "及", "而且"],
    "or": ["或", "或者", "還是"],
    "but": ["但是", "但", "不過", "可是"],
    "because": ["因為", "由於"],
    "so": ["所以", "因此", "那麼", "如此"],
    "if": ["如果", "假如", "若"],
    "then": ["然後", "那麼", "當時"],
    "also": ["也", "亦", "而且"],
    "too": ["也", "太", "過於"],
    "very": ["非常", "很", "十分"],
    "really": ["真的", "確實", "實在"],
    "just": ["只是", "剛剛", "恰好"],
    "only": ["只有", "僅僅", "唯一"],
    "now": ["現在", "如今", "此刻"],
    "today": ["今天", "今日"],
    "tomorrow": ["明天", "明日"],
    "yesterday": ["昨天", "昨日"],
    "morning": ["早上", "早晨", "上午"],
    "afternoon": ["下午", "午後"],
    "evening": ["晚上", "傍晚"],
    "night": ["夜晚", "晚上", "夜間"],
    "time": ["時間", "時候", "次數"],
    "day": ["天", "日", "日子", "白天"],
    "week": ["星期", "週", "禮拜"],
    "month": ["月", "月份"],
    "year": ["年", "年份", "歲"],
    "hour": ["小時", "鐘頭"],
    "minute": ["分鐘", "片刻"],
    "second": ["秒", "第二"],
    "people": ["人", "人們", "人民", "大家"],
    "person": ["人", "個人"],
    "man": ["男人", "男士", "人"],
    "woman": ["女人", "女士", "婦女"],
    "child": ["孩子", "兒童", "小孩"],
    "children": ["孩子們", "兒童", "小孩"],
    "boy": ["男孩", "男仔"],
    "girl": ["女孩", "女仔"],
    "friend": ["朋友", "友人"],
    "family": ["家庭", "家人", "家族"],
    "father": ["父親", "爸爸"],
    "mother": ["母親", "媽媽"],
    "dad": ["爸爸", "老爸"],
    "mom": ["媽媽", "老媽"],
    "brother": ["兄弟", "哥哥", "弟弟"],
    "sister": ["姊妹", "姐姐", "妹妹"],
    "love": ["愛", "喜愛", "愛情"],
    "like": ["喜歡", "像", "好像"],
    "hate": ["討厭", "恨", "憎恨"],
    "happy": ["快樂", "開心", "高興", "幸福"],
    "sad": ["傷心", "難過", "悲傷"],
    "angry": ["生氣", "憤怒", "嬲"],
    "tired": ["累", "疲倦", "疲累"],
    "busy": ["忙碌", "忙"],
    "free": ["免費", "自由", "空閒"],
    "bad": ["壞", "不好", "糟糕", "差"],
    "great": ["很棒", "偉大", "極好", "非常好"],
    "nice": ["不錯", "好", "友善", "美好"],
    "fine": ["好", "不錯", "晴朗", "罰款"],
    "cool": ["酷", "涼爽", "冷靜"],
    "big": ["大", "大型", "重大"],
    "small": ["小", "小型", "微小"],
    "new": ["新", "新的", "最新"],
    "old": ["舊", "老", "古老"],
    "young": ["年輕", "年幼"],
    "hot": ["熱", "炎熱", "辣", "熱門"],
    "cold": ["冷", "寒冷", "感冒"],
    "warm": ["溫暖", "暖和"],
    "fast": ["快", "快速", "迅速"],
    "slow": ["慢", "緩慢"],
    "high": ["高", "高度"],
    "low": ["低", "矮"],
    "long": ["長", "漫長"],
    "short": ["短", "矮"],
    "right": ["對", "正確", "右邊", "權利"],
    "wrong": ["錯", "錯誤"],
    "true": ["真", "真實", "正確"],
    "false": ["假", "錯誤", "虛假"],
    "easy": ["容易", "簡單", "輕鬆"],
    "hard": ["困難", "硬", "努力"],
    "difficult": ["困難", "艱難"],
    "simple": ["簡單", "單純", "簡樸"],
    "important": ["重要", "重大"],
    "work": ["工作", "運作", "作品"],
    "job": ["工作", "職業", "職位"],
    "home": ["家", "家鄉", "主頁"],
    "house": ["房子", "房屋", "住宅"],
    "school": ["學校", "學院"],
    "office": ["辦公室", "辦事處"],
    "company": ["公司", "陪伴"],
    "money": ["錢", "金錢", "貨幣"],
    "price": ["價格", "價錢"],
    "water": ["水", "飲水", "澆水"],
    "food": ["食物", "食品", "糧食"],
    "coffee": ["咖啡"],
    "tea": ["茶", "茶葉"],
    "eat": ["吃", "食"],
    "drink": ["喝", "飲", "飲料"],
    "sleep": ["睡覺", "睡眠"],
    "go": ["去", "走", "前往"],
    "come": ["來", "來到"],
    "see": ["看見", "看", "明白"],
    "look": ["看", "看起來", "尋找"],
    "watch": ["觀看", "手錶", "留意"],
    "hear": ["聽見", "聽到"],
    "listen": ["聽", "聆聽"],
    "say": ["說", "講"],
    "speak": ["說話", "講", "發言"],
    "talk": ["談話", "聊天", "討論"],
    "tell": ["告訴", "講述"],
    "ask": ["問", "詢問", "請求"],
    "answer": ["回答", "答案", "回覆"],
    "know": ["知道", "認識", "了解"],
    "think": ["想", "認為", "思考"],
    "feel": ["感覺", "覺得", "感受"],
    "want": ["想要", "需要", "希望"],
    "need": ["需要", "需求"],
    "help": ["幫助", "幫忙", "協助"],
    "make": ["製作", "使", "讓", "製造"],
    "do": ["做", "幹", "完成"],
    "have": ["有", "擁有", "吃"],
    "get": ["得到", "獲取", "收到"],
    "give": ["給", "給予", "贈送"],
    "take": ["拿", "取", "帶", "花費"],
    "use": ["使用", "運用", "用途"],
    "find": ["找到", "發現", "尋找"],
    "buy": ["買", "購買"],
    "sell": ["賣", "出售", "銷售"],
    "pay": ["付款", "支付", "薪水"],
    "open": ["打開", "開啟", "開放"],
    "close": ["關閉", "關", "親近"],
    "start": ["開始", "啟動", "出發"],
    "stop": ["停止", "停", "車站"],
    "wait": ["等", "等待", "等候"],
    "read": ["閱讀", "讀", "看書"],
    "write": ["寫", "書寫", "編寫"],
    "learn": ["學習", "學會", "得知"],
    "study": ["學習", "研究", "書房"],
    "play": ["玩", "播放", "比賽", "演奏"],
    "run": ["跑", "奔跑", "運行", "經營"],
    "walk": ["走", "步行", "散步"],
    "live": ["居住", "生活", "活著", "直播"],
    "book": ["書", "書籍", "預訂"],
    "phone": ["電話", "手機"],
    "computer": ["電腦", "計算機"],
    "internet": ["互聯網", "網路"],
    "email": ["電郵", "電子郵件"],
    "software": ["軟件", "軟體"],
    "car": ["汽車", "車"],
    "bus": ["巴士", "公車"],
    "train": ["火車", "列車", "訓練"],
    "world": ["世界", "全球"],
    "life": ["生活", "生命", "人生"],
    "name": ["名字", "名稱", "姓名"],
    "question": ["問題", "疑問", "提問"],
    "problem": ["問題", "難題"],
    "idea": ["想法", "主意", "概念"],
    "way": ["方法", "道路", "方式"],
    "place": ["地方", "地點", "位置"],
    "thing": ["東西", "事情", "事物"],
    "word": ["詞", "字", "單詞", "話"],
    "language": ["語言"],
    "english": ["英文", "英語"],
    "chinese": ["中文", "漢語", "華語", "中國人"],
    "cantonese": ["廣東話", "粵語"],
    "china": ["中國"],
    "hongkong": ["香港"],
    "taiwan": ["台灣", "臺灣"],
    "japan": ["日本"],
    "apple": ["蘋果"],
    "music": ["音樂"],
    "movie": ["電影"],
    "game": ["遊戲", "比賽"],
    "news": ["新聞", "消息"],
    "weather": ["天氣"],
    "rain": ["雨", "下雨"],
    "sun": ["太陽", "陽光"],
    "moon": ["月亮", "月球"],
    "star": ["星星", "明星"],
    "one": ["一", "一個"],
    "two": ["二", "兩", "兩個"],
    "three": ["三", "三個"],
    "four": ["四", "四個"],
    "five": ["五", "五個"],
    "six": ["六", "六個"],
    "seven": ["七", "七個"],
    "eight": ["八", "八個"],
    "nine": ["九", "九個"],
    "ten": ["十", "十個"],
    "hundred": ["百", "一百"],
    "thousand": ["千", "一千"],
    "million": ["百萬"],
    "zero": ["零"],
    "first": ["第一", "首先", "最初"],
    "last": ["最後", "上一個", "持續"],
    "next": ["下一個", "其次", "緊接著"],
    "all": ["全部", "所有", "都"],
    "some": ["一些", "某些"],
    "many": ["許多", "很多"],
    "much": ["很多", "非常"],
    "more": ["更多", "更"],
    "most": ["最多", "大多數", "最"],
    "very": ["非常", "很", "十分"],
    "can": ["可以", "能", "能夠", "罐頭"],
    "will": ["會", "將", "將會", "意志"],
    "would": ["會", "將會", "願意"],
    "should": ["應該", "應當"],
    "must": ["必須", "一定"],
    "may": ["可能", "可以", "五月"],
    "might": ["可能", "也許"],
    "is": ["是"],
    "am": ["是"],
    "are": ["是"],
    "was": ["是", "曾經"],
    "were": ["是", "曾經"],
    "be": ["是", "成為", "存在"],
    "been": ["曾經", "一直是"],
    "in": ["在", "裏面", "之內"],
    "on": ["在", "上面", "開啟"],
    "at": ["在", "於"],
    "to": ["到", "向", "給", "往"],
    "from": ["從", "來自"],
    "with": ["與", "和", "帶著", "用"],
    "for": ["為了", "給", "對於"],
    "of": ["的"],
    "about": ["關於", "大約"],
    "into": ["進入", "變成"],
    "out": ["出去", "外面", "出"],
    "up": ["向上", "上面", "起"],
    "down": ["向下", "下面", "落"],
    "over": ["超過", "結束", "在上方"],
    "under": ["在下面", "低於"],
    "after": ["之後", "以後"],
    "before": ["之前", "以前"],
    "again": ["再次", "又", "再"],
    "always": ["總是", "一直", "永遠"],
    "never": ["從不", "絕不", "永不"],
    "often": ["經常", "時常", "常常"],
    "sometimes": ["有時", "有時候"],
    "already": ["已經"],
    "still": ["仍然", "依然", "靜止"],
    "soon": ["很快", "不久"],
    "maybe": ["也許", "可能", "大概"],
    "perhaps": ["也許", "可能", "大概"],
    "sure": ["確定", "當然", "肯定"],
    "ofcourse": ["當然"],
    "please": ["請", "麻煩", "拜託"],
    "monday": ["星期一", "週一"],
    "tuesday": ["星期二", "週二"],
    "wednesday": ["星期三", "週三"],
    "thursday": ["星期四", "週四"],
    "friday": ["星期五", "週五"],
    "saturday": ["星期六", "週六"],
    "sunday": ["星期日", "週日"],
    "january": ["一月"],
    "february": ["二月"],
    "march": ["三月", "行軍"],
    "april": ["四月"],
    "june": ["六月"],
    "july": ["七月"],
    "august": ["八月"],
    "september": ["九月"],
    "october": ["十月"],
    "november": ["十一月"],
    "december": ["十二月"],
    "red": ["紅色", "紅"],
    "blue": ["藍色", "藍"],
    "green": ["綠色", "綠"],
    "yellow": ["黃色", "黃"],
    "black": ["黑色", "黑"],
    "white": ["白色", "白"],
    "orange": ["橙色", "橙", "橘子"],
    "purple": ["紫色", "紫"],
    "pink": ["粉紅色", "粉紅"],
    "gray": ["灰色", "灰"],
    "grey": ["灰色", "灰"],
    "brown": ["棕色", "啡色", "褐色"],
}


def download_cached(url: str, dest: pathlib.Path) -> pathlib.Path:
    if dest.is_file() and dest.stat().st_size > 0:
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    print(f"[BuildEn2Zh] Downloading {dest.name}...")
    tmp = dest.with_suffix(dest.suffix + ".tmp")
    req = urllib.request.Request(url, headers={"User-Agent": "KeyKeyMac-BuildEn2Zh/1.0"})
    with urllib.request.urlopen(req, timeout=60) as resp, open(tmp, "wb") as out:
        while True:
            chunk = resp.read(65536)
            if not chunk:
                break
            out.write(chunk)
    os.replace(tmp, dest)
    return dest


def load_opencc_map(path: pathlib.Path) -> dict[str, str]:
    mapping: dict[str, str] = {}
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.lstrip("\ufeff").strip()
            if not line or line.startswith("#") or "\t" not in line:
                continue
            src, dst_all = line.split("\t", 1)
            dst = dst_all.strip().split()[0]
            if src and dst:
                mapping.setdefault(src, dst)
    return mapping


def greedy_convert(text: str, mapping: dict[str, str], max_len: int) -> str:
    n = len(text)
    out = []
    i = 0
    while i < n:
        matched = False
        upper = min(max_len, n - i)
        for length in range(upper, 0, -1):
            sub = text[i : i + length]
            rep = mapping.get(sub)
            if rep is not None:
                out.append(rep)
                i += length
                matched = True
                break
        if not matched:
            out.append(text[i])
            i += 1
    return "".join(out)


class S2HKConverter:
    def __init__(self, cache_dir: pathlib.Path):
        st_phrases = load_opencc_map(download_cached(OPENCC_URLS["STPhrases.txt"], cache_dir / "STPhrases.txt"))
        st_chars = load_opencc_map(download_cached(OPENCC_URLS["STCharacters.txt"], cache_dir / "STCharacters.txt"))
        self.s2t = dict(st_chars)
        self.s2t.update(st_phrases)
        self.s2t_max = max((len(k) for k in self.s2t), default=1)
        self.hk = load_opencc_map(download_cached(OPENCC_URLS["HKVariants.txt"], cache_dir / "HKVariants.txt"))
        self.hk_max = max((len(k) for k in self.hk), default=1)

    def convert(self, s: str) -> str:
        t = greedy_convert(s, self.s2t, self.s2t_max)
        return greedy_convert(t, self.hk, self.hk_max)


POS_PREFIX_RE = re.compile(
    r"^(?:(?:n|v|vt|vi|a|adj|adv|prep|conj|pron|int|interj|num|art|aux|abbr|pl|pref|suff|modal)\.\s*)+",
    re.IGNORECASE,
)
DOMAIN_TAG_RE = re.compile(r"\[[^\]]*\]|【[^】]*】|\([^)]*\)|（[^）]*）|<[^>]*>|〈[^〉]*〉")
SPLIT_RE = re.compile(r"[,，;；、/]+")
CJK_ONLY_RE = re.compile(r"^[\u3400-\u9FFF\uF900-\uFAFF]+$")
META_SKIP_RE = re.compile(
    r"的过去式|的过去分词|的现在分词|的复数|的第三人称|的比较级|的最高级|人名|姓氏|地名|缩写|字母表|音译"
)


def parse_ecdict_translations(raw_trans: str, conv: S2HKConverter) -> list[str]:
    if not raw_trans:
        return []
    candidates: list[str] = []
    seen: set[str] = set()

    # ECDICT stores literal '\n' inside CSV translation fields
    lines = raw_trans.replace("\\n", "\n").splitlines()
    for line in lines:
        line = line.strip()
        if not line:
            continue
        if META_SKIP_RE.search(line):
            continue
        line = POS_PREFIX_RE.sub("", line).strip()
        line = DOMAIN_TAG_RE.sub("", line).strip()
        if not line:
            continue
        for part in SPLIT_RE.split(line):
            tok = part.strip(" \t\r\n.。:：!！?？~～-—…'\"「」『』")
            if not tok or META_SKIP_RE.search(tok):
                continue
            if not (1 <= len(tok) <= 7):
                continue
            if not CJK_ONLY_RE.match(tok):
                continue
            trad = conv.convert(tok)
            if trad not in seen:
                seen.add(trad)
                candidates.append(trad)
                if len(candidates) >= MAX_CANDS_PER_WORD:
                    return candidates
    return candidates


def parse_int(val: str) -> int:
    try:
        return int(val.strip()) if val and val.strip() else 0
    except ValueError:
        return 0


def main() -> int:
    repo_root = pathlib.Path(__file__).resolve().parent.parent
    cache_dir = repo_root / ".cache" / "en2zh"
    out_cin = repo_root / "DataTables" / "En2Zh.cin"

    conv = S2HKConverter(cache_dir)
    ecdict_path = download_cached(ECDICT_URL, cache_dir / "ecdict.csv")

    print("[BuildEn2Zh] Scanning ecdict.csv for top everyday English words...")
    scored_rows: list[tuple[tuple[int, int, int, int, str], str, str]] = []
    ecdict_by_word: dict[str, str] = {}

    with open(ecdict_path, "r", encoding="utf-8", errors="replace", newline="") as f:
        reader = csv.DictReader(f)
        for row in reader:
            word_raw = (row.get("word") or "").strip()
            if not word_raw or not word_raw.isascii():
                continue
            # Keep clean lowercase alphabetic single words (avoid proper nouns like 'London' unless curated)
            if not word_raw.islower() or not word_raw.isalpha():
                continue
            if not (1 <= len(word_raw) <= 24):
                continue
            trans = (row.get("translation") or "").strip()
            if not trans:
                continue

            ecdict_by_word[word_raw] = trans

            oxford = parse_int(row.get("oxford", "0"))
            collins = parse_int(row.get("collins", "0"))
            bnc = parse_int(row.get("bnc", "0"))
            frq = parse_int(row.get("frq", "0"))
            tags = (row.get("tag") or "").split()

            # Compute composite frequency priority (lower tuple = higher priority)
            is_curated = 0 if word_raw in CURATED_CORE else 1
            is_oxford = 0 if oxford == 1 else 1
            is_basic_tag = 0 if any(t in ("zk", "gk", "cet4") for t in tags) else 1
            best_rank = min(
                bnc if bnc > 0 else 999_999,
                frq if frq > 0 else 999_999,
            )

            # Skip obscure words with no frequency or dictionary prominence
            if is_curated == 1 and is_oxford == 1 and collins < 2 and best_rank > 8000:
                continue

            # Exclude single-letter noise except 'i' and 'a'
            if len(word_raw) == 1 and word_raw not in ("i", "a"):
                continue

            priority = (is_curated, is_oxford, -collins, is_basic_tag, best_rank, word_raw)
            scored_rows.append((priority, word_raw, trans))

    scored_rows.sort(key=lambda item: item[0])

    entries: dict[str, list[str]] = {}

    # Seed curated core words first (merging ECDICT supplementary meanings behind curated #1..N)
    for word, core_cands in CURATED_CORE.items():
        merged = list(core_cands)
        if word in ecdict_by_word:
            for extra in parse_ecdict_translations(ecdict_by_word[word], conv):
                if extra not in merged and len(merged) < MAX_CANDS_PER_WORD:
                    merged.append(extra)
        entries[word] = merged

    # Fill up to TARGET_WORD_COUNT with highest-priority everyday Oxford/Collins/BNC words
    for _, word, trans in scored_rows:
        if len(entries) >= TARGET_WORD_COUNT:
            break
        if word in entries:
            continue
        cands = parse_ecdict_translations(trans, conv)
        if cands:
            entries[word] = cands

    # Emit sorted .cin table
    out_cin.parent.mkdir(parents=True, exist_ok=True)
    total_pairs = 0
    with open(out_cin, "w", encoding="utf-8", newline="\n") as out:
        out.write("# KeyKey English-to-Traditional-Chinese Translation Table (翻譯)\n")
        out.write("# Built from MIT skywind3000/ECDICT (Oxford 3000 + top Collins/BNC everyday words)\n")
        out.write("# converted to HK Traditional Chinese via Apache-2.0 BYVoid/OpenCC.\n")
        out.write("%gen_inp\n")
        out.write("%ename 翻譯\n")
        out.write("%cname 翻譯\n")
        out.write("%tcname 翻譯\n")
        out.write("%scname 翻译\n")
        out.write("%encoding UTF-8\n")
        out.write("%selkey 1234567890\n")
        out.write("%max_keystroke 32\n")
        out.write("%auto_compose true\n")
        out.write("%keyname begin\n")
        for ch in "abcdefghijklmnopqrstuvwxyz":
            out.write(f"{ch} {ch}\n")
        out.write("%keyname end\n")
        out.write("%chardef begin\n")
        for word in sorted(entries.keys()):
            for cand in entries[word]:
                out.write(f"{word} {cand}\n")
                total_pairs += 1
        out.write("%chardef end\n")

    print(f"[BuildEn2Zh] Wrote {out_cin} ({len(entries):,} English words, {total_pairs:,} translation pairs)")
    for sample in ["good", "yes", "he", "she", "hello", "thanks", "computer", "friend", "tomorrow", "happy", "love", "water"]:
        print(f"  sample '{sample}' -> {entries.get(sample)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
