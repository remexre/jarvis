// C++ as programs have it: containers, templates, virtual functions, exceptions.
#include <algorithm>
#include <iostream>
#include <map>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace geo {
struct Point {
  double x = 0, y = 0;
  friend Point operator+(Point a, Point b) { return {a.x + b.x, a.y + b.y}; }
  friend bool operator<(Point a, Point b) { return a.x != b.x ? a.x < b.x : a.y < b.y; }
};
class Shape {
public:
  virtual ~Shape() = default;
  virtual double area() const = 0;
  virtual std::string name() const { return "shape"; }
};
class Rect final : public Shape {
  Point a, b;
public:
  Rect(Point a, Point b) : a(a), b(b) {
    if (b < a) throw std::invalid_argument("corners the wrong way round");
  }
  double area() const override { return (b.x - a.x) * (b.y - a.y); }
  std::string name() const override { return "rect"; }
};
class Group : public Shape {
  std::vector<std::unique_ptr<Shape>> all;
public:
  template <class T, class... A> T &add(A &&...a) {
    auto p = std::make_unique<T>(std::forward<A>(a)...);
    T &r = *p;
    all.push_back(std::move(p));
    return r;
  }
  double area() const override {
    double sum = 0;
    std::for_each(all.begin(), all.end(), [&](auto &p) { sum += p->area(); });
    return sum;
  }
};
} // namespace geo

struct Token {
  enum { Number, Word, Op } kind;
  long value;
  std::string word;
  bool is(char c) const { return kind == Op && value == c; }
};

static std::vector<Token> lex(std::string_view s) {
  std::vector<Token> out;
  for (size_t i = 0; i < s.size();) {
    if (std::isdigit((unsigned char)s[i])) {
      long v = 0;
      while (i < s.size() && std::isdigit((unsigned char)s[i])) v = v * 10 + (s[i++] - '0');
      out.push_back({Token::Number, v, {}});
    } else if (std::isalpha((unsigned char)s[i])) {
      std::string w;
      while (i < s.size() && std::isalnum((unsigned char)s[i])) w += s[i++];
      out.push_back({Token::Word, 0, std::move(w)});
    } else {
      if (s[i] != ' ') out.push_back({Token::Op, s[i], {}});
      i++;
    }
  }
  return out;
}

class Parser {
  std::vector<Token> in;
  size_t at = 0;
  const std::map<std::string, long> &vars;
  bool op(char c) {
    bool yes = at < in.size() && in[at].is(c);
    at += yes;
    return yes;
  }
  long atom() {
    if (op('(')) {
      long v = sum();
      if (!op(')')) throw std::runtime_error("no )");
      return v;
    }
    if (at >= in.size()) throw std::runtime_error("early end");
    switch (const Token &t = in[at++]; t.kind) {
    case Token::Number: return t.value;
    case Token::Word: return vars.at(t.word);
    default: throw std::runtime_error("what?");
    }
  }
  long product() {
    long v = atom();
    for (;;) {
      if (op('*')) v *= atom();
      else if (op('/')) v /= atom();
      else return v;
    }
  }
public:
  Parser(std::string_view s, const std::map<std::string, long> &vars) : in(lex(s)), vars(vars) {}
  long sum() {
    long v = product();
    for (;;) {
      if (op('+')) v += product();
      else if (op('-')) v -= product();
      else return v;
    }
  }
};

template <int N> constexpr long fib = fib<N - 1> + fib<N - 2>;
template <> constexpr long fib<0> = 0;
template <> constexpr long fib<1> = 1;

template <class... T> void show(const T &...t) {
  ((std::cout << t << ' '), ...);
  std::cout << std::endl;
}

int main() {
  geo::Group g;
  g.add<geo::Rect>(geo::Point{0, 0}, geo::Point{2, 3} + geo::Point{1, 1});
  g.add<geo::Group>().add<geo::Rect>(geo::Point{1, 1}, geo::Point{4, 2});
  try {
    g.add<geo::Rect>(geo::Point{3, 3}, geo::Point{});
  } catch (const std::exception &e) {
    std::cout << e.what() << '\n';
  }
  std::map<std::string, long> vars{{"x", 7}, {"y", fib<30>}};
  std::vector<std::pair<std::string, long>> list;
  for (auto s : {"1 + 2 * 3", "(x - 4) * (x + 4)", "y / x", "nope", "(1"}) {
    try {
      list.emplace_back(s, Parser(s, vars).sum());
    } catch (const std::out_of_range &) {
      list.emplace_back("unknown", -1);
    } catch (const std::runtime_error &e) {
      list.emplace_back(e.what(), -2);
    }
  }
  std::sort(list.begin(), list.end(), [](auto &a, auto &b) { return a.second > b.second; });
  for (auto &[text, value] : list) show(text, value);
  show(g.name(), g.area(), 'c', 42);
}
