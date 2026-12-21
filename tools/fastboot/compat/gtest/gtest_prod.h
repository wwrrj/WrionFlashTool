// Minimal stand-in for googletest's gtest_prod.h: only FRIEND_TEST is used by
// the libraries fastboot links (tests are not built here).
#pragma once
#define FRIEND_TEST(test_case_name, test_name) friend class test_case_name##_##test_name##_Test
